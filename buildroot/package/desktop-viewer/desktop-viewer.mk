################################################################################
#
# desktop-viewer
#
################################################################################

# Debe coincidir con DV_VERSION de scripts/versions.env (lo comprueba tests/test_install.sh)
DESKTOP_VIEWER_VERSION = 0.1.0
# El código es este mismo repositorio
DESKTOP_VIEWER_SITE = $(BR2_EXTERNAL_DESKTOP_VIEWER_PATH)/..
DESKTOP_VIEWER_SITE_METHOD = local
DESKTOP_VIEWER_LICENSE = Apache-2.0
DESKTOP_VIEWER_LICENSE_FILES = LICENSE
DESKTOP_VIEWER_OVERRIDE_SRCDIR_RSYNC_EXCLUSIONS = \
	--exclude service/target --exclude buildroot/.cache --exclude buildroot/output --exclude old
DESKTOP_VIEWER_DEPENDENCIES = host-pkgconf gstreamer1 gst1-plugins-base gst1-plugins-bad

# Toolchain de Rust fijado (scripts/build-image.sh exporta DV_CARGO y RUSTUP_TOOLCHAIN).
# Con --target, RUSTFLAGS solo afecta al binario final, no a los build scripts que corren en el host.
DV_CARGO ?= cargo
DESKTOP_VIEWER_RUST_TARGET = x86_64-unknown-linux-gnu

define DESKTOP_VIEWER_BUILD_CMDS
	cd $(@D)/service && $(TARGET_MAKE_ENV) \
		PKG_CONFIG="$(PKG_CONFIG_HOST_BINARY)" \
		PKG_CONFIG_ALLOW_CROSS=1 \
		PKG_CONFIG_SYSROOT_DIR="$(STAGING_DIR)" \
		PKG_CONFIG_LIBDIR="$(STAGING_DIR)/usr/lib/pkgconfig:$(STAGING_DIR)/usr/share/pkgconfig" \
		CC_x86_64_unknown_linux_gnu="$(TARGET_CC)" \
		AR_x86_64_unknown_linux_gnu="$(TARGET_AR)" \
		RUSTFLAGS="-C linker=$(TARGET_CC)" \
		$(DV_CARGO) build --release --locked --offline --target $(DESKTOP_VIEWER_RUST_TARGET)
endef

define DESKTOP_VIEWER_INSTALL_TARGET_CMDS
	$(INSTALL) -D -m 0755 $(@D)/service/target/$(DESKTOP_VIEWER_RUST_TARGET)/release/desktop-viewer \
		$(TARGET_DIR)/usr/bin/desktop-viewer
	$(INSTALL) -D -m 0755 $(@D)/scripts/lib/dv-compositor $(TARGET_DIR)/usr/lib/desktop-viewer/dv-compositor
	$(INSTALL) -D -m 0755 $(@D)/scripts/lib/dv-webapp $(TARGET_DIR)/usr/lib/desktop-viewer/dv-webapp
	$(INSTALL) -D -m 0644 $(@D)/web/touch-test.html $(TARGET_DIR)/usr/share/desktop-viewer/touch-test.html
	$(INSTALL) -D -m 0644 $(@D)/udev/70-desktop-viewer.rules $(TARGET_DIR)/etc/udev/rules.d/70-desktop-viewer.rules
	$(INSTALL) -D -m 0644 $(@D)/systemd/desktop-viewer.modules-load $(TARGET_DIR)/etc/modules-load.d/desktop-viewer.conf
	$(INSTALL) -D -m 0644 $(@D)/docs/despliegue.md $(TARGET_DIR)/usr/share/doc/desktop-viewer/despliegue.md
	# Configuración por defecto (el overlay de la placa la sustituye)
	[ -f $(TARGET_DIR)/etc/desktop-viewer/config.toml ] || \
		$(INSTALL) -D -m 0644 $(@D)/config/config.example.toml $(TARGET_DIR)/etc/desktop-viewer/config.toml
	[ -f $(TARGET_DIR)/etc/desktop-viewer/app.env ] || \
		$(INSTALL) -D -m 0644 $(@D)/config/app.env.example $(TARGET_DIR)/etc/desktop-viewer/app.env
endef

define DESKTOP_VIEWER_INSTALL_INIT_SYSTEMD
	for u in desktop-viewer.target desktop-viewer.service desktop-viewer-compositor.service desktop-viewer-tls.service; do \
		sed -e 's|@BINDIR@|/usr/bin|g' -e 's|@LIBEXECDIR@|/usr/lib/desktop-viewer|g' \
			-e 's|@DOCDIR@|/usr/share/doc/desktop-viewer|g' $(@D)/systemd/$$u \
			> $(TARGET_DIR)/usr/lib/systemd/system/$$u || exit 1; \
	done
	mkdir -p $(TARGET_DIR)/usr/lib/systemd/system-preset
	printf 'enable desktop-viewer*\n' > $(TARGET_DIR)/usr/lib/systemd/system-preset/80-desktop-viewer.preset
endef

# Usuario aislado: sin acceso al grupo input (solo a sus dispositivos virtuales, por udev)
define DESKTOP_VIEWER_USERS
	desktop-viewer -1 desktop-viewer -1 * /var/lib/desktop-viewer - render,video desktop-viewer (kiosco remoto)
endef

define DESKTOP_VIEWER_LINUX_CONFIG_FIXUPS
	$(call KCONFIG_ENABLE_OPT,CONFIG_INPUT_UINPUT)
	$(call KCONFIG_ENABLE_OPT,CONFIG_TMPFS_POSIX_ACL)
endef

$(eval $(generic-package))
