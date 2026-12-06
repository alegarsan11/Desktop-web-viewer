# Integración del visor en otra aplicación (iframe)

Esta guía es para el equipo que incrusta el visor remoto en su propia aplicación web (la **app padre**)
e implementa allí la **política de control**: quién ve, quién controla y cuándo cambia.

El visor no toma decisiones de política. Solo ofrece mecanismos para que la app padre las haga cumplir:

| Mecanismo | Para qué |
|---|---|
| Token JWT HS256 con `mode: control \| view` | Decidir al abrir la sesión si un usuario puede controlar |
| Caducidad del token (`exp`) | Las sesiones se cierran solas al caducar, salvo que se renueven |
| Renovación sin reconectar (`dv:set-token`) | Prolongar la sesión o cambiar de modo sin cortar el vídeo |
| API de administración (servidor a servidor) | Quitar o dar el control, o expulsar a alguien, al instante |
| `postMessage` | Coordinar la interfaz del iframe con la app padre |

## 1. Configurar el visor

En `/etc/desktop-viewer/config.toml`:

```toml
[auth]
mode = "jwt"
secret_file = "/etc/desktop-viewer/jwt.secret"   # secreto compartido con el backend de la app padre

[embed]
allowed_origins = ["https://panel.example.com"]  # origen(es) de la app padre, sin barra final
```

Generar el secreto (al menos 32 bytes) y compartirlo con el backend de la app padre por un canal seguro:

```bash
sudo sh -c 'head -c 48 /dev/urandom | base64 > /etc/desktop-viewer/jwt.secret'
sudo chown root:desktop-viewer /etc/desktop-viewer/jwt.secret && sudo chmod 640 /etc/desktop-viewer/jwt.secret
sudo systemctl restart desktop-viewer
```

`allowed_origins` hace dos cosas: permite incrustar el visor (cabecera `Content-Security-Policy: frame-ancestors`)
y limita quién puede hablarle por `postMessage`.

El secreto se usa tal como está escrito en el fichero (sin espacios ni salto de línea final): la app padre
debe firmar con exactamente esos bytes.

## 2. Emitir tokens (backend de la app padre)

El token es un JWT estándar **HS256**. Claims:

| Claim | Obligatorio | Valor |
|---|---|---|
| `exp` | sí | Caducidad (segundos desde epoch). Recomendado: 5–15 minutos |
| `mode` | no (por defecto `view`) | `control` (ver y controlar), `view` (solo ver) o `admin` (solo API de administración) |
| `sub` | recomendado | Identificador del usuario. Una sesión solo se puede renovar con un token del mismo `sub` |
| `nbf` | no | No válido antes de esta fecha |

Se admite un desfase de reloj de 30 s. Nunca generes el token en el navegador: el secreto no debe salir del backend.

Node.js (`jsonwebtoken`):

```js
const jwt = require('jsonwebtoken');
const secret = fs.readFileSync('/ruta/jwt.secret', 'utf8').trim();
const token = jwt.sign({ sub: user.id, mode: 'control' }, secret, { algorithm: 'HS256', expiresIn: '10m' });
```

Python (`PyJWT`):

```python
import jwt, time
secret = open('/ruta/jwt.secret').read().strip()
token = jwt.encode({'sub': user_id, 'mode': 'view', 'exp': int(time.time()) + 600}, secret, algorithm='HS256')
```

Para probar sin la app padre: `desktop-viewer --config /etc/desktop-viewer/config.toml token --mode control --sub prueba`.

## 3. Incrustar el visor

```html
<iframe id="visor"
        src="https://host-visor:8443/?ui=0#token=TOKEN"
        allow="fullscreen"
        style="width:100%; aspect-ratio:16/9; border:0"></iframe>
```

- El token va en el **fragmento** (`#token=`). El navegador no lo envía en la petición de la página, así que no
  queda en logs ni en cabeceras `Referer`. El visor lo borra de la URL al leerlo.
- `?ui=0` oculta la barra propia del visor (la app padre pone sus controles). `?debug=1` muestra estadísticas.
- Si no hay token en la URL, el visor espera a que la app padre se lo envíe (`dv:reconnect`), así que el iframe
  se puede cargar antes de tenerlo.
- El certificado del visor debe ser válido para el navegador. Con uno autofirmado el iframe no carga.

## 4. Mensajes `postMessage`

Desde la app padre hacia el visor (`iframe.contentWindow.postMessage(msg, 'https://host-visor:8443')`):

| Mensaje | Efecto |
|---|---|
| `{type:'dv:set-token', token}` | Renueva el token de la sesión **sin reconectar**. Si el nuevo es `view`, el control se retira al momento |
| `{type:'dv:reconnect', token?}` | Cierra y abre otra sesión (con el token nuevo si se da) |
| `{type:'dv:set-input', enabled}` | Activa o desactiva el envío de entrada **en el navegador** (comodidad de interfaz, no seguridad) |
| `{type:'dv:set-compat', enabled}` | Fuerza el modo táctil: `true` = gestos traducidos a ratón y rueda, `false` = toques reales. No suele hacer falta: el servidor lo elige según la aplicación (`input.touch_mode`) |

Desde el visor hacia la app padre (escuchar `message` y comprobar `event.origin`):

| Mensaje | Cuándo |
|---|---|
| `{type:'dv:ready'}` | El visor ha cargado |
| `{type:'dv:state', state, input}` | Cambio de estado: `connecting`, `connected`, `reconnecting`, `unauthorized` o `error`. `input` indica si puede controlar |
| `{type:'dv:stats', rtt, fps, kbps, jitterMs, width, height, input, compat}` | Cada 2 s |
| `{type:'dv:token-expiring', exp}` | 60 s antes de que caduque el token: hay que enviar uno nuevo con `dv:set-token` |
| `{type:'dv:token-expired'}` | Falta el token, es inválido o ha caducado: hay que enviar uno con `dv:reconnect` |

```js
const visor = document.getElementById('visor');
const ORIGEN = 'https://host-visor:8443';
window.addEventListener('message', async (e) => {
  if (e.origin !== ORIGEN || e.source !== visor.contentWindow) return;
  if (e.data.type === 'dv:token-expiring') {
    const { token } = await (await fetch('/api/visor/token')).json();   // tu backend
    visor.contentWindow.postMessage({ type: 'dv:set-token', token }, ORIGEN);
  }
  if (e.data.type === 'dv:token-expired') {
    const { token } = await (await fetch('/api/visor/token')).json();
    visor.contentWindow.postMessage({ type: 'dv:reconnect', token }, ORIGEN);
  }
});
```

## 5. API de administración (backend de la app padre → visor)

Para hacer cumplir la política aunque un navegador no colabore. Solo funciona con `auth.mode = "jwt"` y con un
token cuyo `mode` sea `admin`. Ese token no sirve para abrir sesiones de vídeo.

| Petición | Efecto |
|---|---|
| `GET /api/admin/sessions` | Lista `[{id, sub, mode, exp, connected}]` |
| `POST /api/admin/sessions/{id}` con `{"mode":"view"}` o `{"mode":"control"}` | Cambia el modo **al instante**; al pasar a `view` suelta los dedos y teclas pulsados |
| `DELETE /api/admin/sessions/{id}` | Cierra la sesión |

```bash
ADMIN=$(desktop-viewer --config /etc/desktop-viewer/config.toml token --mode admin --ttl 60)
curl -s -H "Authorization: Bearer $ADMIN" https://host-visor:8443/api/admin/sessions
curl -s -X POST -H "Authorization: Bearer $ADMIN" -H 'Content-Type: application/json' \
     -d '{"mode":"view"}' https://host-visor:8443/api/admin/sessions/ID
```

## 6. Pasos para implementar la política de control en la app padre

1. **Modelo.** Decide la política. Por ejemplo: un único controlador a la vez, que cede o pide el control, con un
   supervisor que puede quitárselo. Guarda en el backend quién controla ahora.
2. **Emisión.** Endpoint propio (p. ej. `GET /api/visor/token`) que autentica al usuario con tu sistema y devuelve un
   token con `sub` = usuario y `mode` = `control` solo si es el controlador actual; si no, `view`. `exp` corto (5–15 min).
3. **Incrustación.** Carga el iframe con ese token en el fragmento (sección 3) y escucha los mensajes (sección 4).
4. **Renovación.** Ante `dv:token-expiring`, pide un token nuevo y envíalo con `dv:set-token`. Así también se aplican
   los cambios de modo que haya habido mientras tanto.
5. **Cambio de controlador (ceder o pedir el control).**
   - Actualiza en tu backend quién controla.
   - Con la API de administración, pasa a `view` la sesión del controlador anterior (`GET /api/admin/sessions` para
     encontrarla por `sub`) y a `control` la del nuevo. El efecto es inmediato y no depende del navegador.
   - Opcional: envía a cada iframe un token acorde con `dv:set-token` para que la interfaz lo refleje (`dv:state.input`).
6. **Revocación.** Para expulsar a alguien: `DELETE /api/admin/sessions/{id}` y deja de emitirle tokens. Si no se usa
   la API de administración, el límite superior de revocación es la duración del token (`exp`).
7. **Interfaz.** El visor no muestra quién controla: es cosa de la app padre. Usa `dv:state` (`input`) para mostrarlo y `dv:set-input` para desactivar la entrada en la
   interfaz (por ejemplo, mientras se muestra un diálogo encima del iframe).
8. **Pruebas.** Comprueba que:
   - un token `view` no mueve nada en el host;
   - un token caducado da `dv:token-expired`;
   - al quitar el control por la API de administración, el usuario deja de controlar sin recargar;
   - un origen que no está en `allowed_origins` no puede incrustar el visor.

## 7. Qué hace cumplir el visor y qué no

- El servidor descarta la entrada de cualquier sesión que no sea `control`. Ocultar la interfaz en el navegador
  (`dv:set-input`) es solo comodidad.
- Varias sesiones `control` a la vez son posibles: el visor no arbitra. Si tu política es de un solo controlador,
  la app padre debe emitir un único token `control` y corregir con la API de administración.
- Al desconectarse o perder el control, el servidor suelta los dedos, teclas y botones de esa sesión.
