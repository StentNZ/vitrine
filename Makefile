# vitrine — build, check and install.
#
# The thumbnailer must live under /usr: GNOME runs thumbnailers in a bubblewrap
# sandbox that only exposes /usr, so ~/.local/bin would not be reachable.
# That is why PREFIX defaults to /usr/local and `install` needs sudo.

PREFIX  ?= /usr/local
DESTDIR ?=
CARGO   ?= cargo

BINDIR  := $(DESTDIR)$(PREFIX)/bin
DATADIR := $(DESTDIR)$(PREFIX)/share
APP_ID  := io.github.stentnz.Vitrine

.PHONY: all build test lint fmt install uninstall deb windows release icons clean refresh-thumbnails

all: build

build:
	$(CARGO) build --release --workspace

test:
	$(CARGO) test --workspace

lint:
	$(CARGO) fmt --all --check
	$(CARGO) clippy --workspace --all-targets -- -D warnings

fmt:
	$(CARGO) fmt --all

install:
	@test -x target/release/vitrine-thumbnailer -a -x target/release/vitrine || \
		{ echo "Run 'make build' first (as your user, not root)."; exit 1; }
	install -Dm755 target/release/vitrine-thumbnailer $(BINDIR)/vitrine-thumbnailer
	install -Dm755 target/release/vitrine         $(BINDIR)/vitrine
	install -d $(DATADIR)/thumbnailers
	sed 's|/usr/bin/|$(PREFIX)/bin/|g' data/vitrine.thumbnailer > $(DATADIR)/thumbnailers/vitrine.thumbnailer
	chmod 644 $(DATADIR)/thumbnailers/vitrine.thumbnailer
	install -Dm644 data/$(APP_ID).desktop      $(DATADIR)/applications/$(APP_ID).desktop
	install -Dm644 data/$(APP_ID).metainfo.xml $(DATADIR)/metainfo/$(APP_ID).metainfo.xml
	install -Dm644 data/icons/$(APP_ID).svg    $(DATADIR)/icons/hicolor/scalable/apps/$(APP_ID).svg
	-[ -z "$(DESTDIR)" ] && update-desktop-database -q $(DATADIR)/applications
	-[ -z "$(DESTDIR)" ] && gtk4-update-icon-cache -q -t -f $(DATADIR)/icons/hicolor

uninstall:
	rm -f $(BINDIR)/vitrine-thumbnailer $(BINDIR)/vitrine
	rm -f $(DATADIR)/thumbnailers/vitrine.thumbnailer
	rm -f $(DATADIR)/applications/$(APP_ID).desktop
	rm -f $(DATADIR)/metainfo/$(APP_ID).metainfo.xml
	rm -f $(DATADIR)/icons/hicolor/scalable/apps/$(APP_ID).svg

# Builds target/debian/vitrine_<version>_<arch>.deb with both programs.
deb: build
	$(CARGO) deb -p viewer --no-build

# Windows binaries and installer, cross-compiled with MinGW-w64:
#   rustup target add x86_64-pc-windows-gnu && sudo apt install mingw-w64
# (on Windows itself use windows\package.ps1 instead).
WIN_TARGET := x86_64-pc-windows-gnu
WIN_DIR    := target/$(WIN_TARGET)/release
windows:
	$(CARGO) build --release --target $(WIN_TARGET) -p viewer -p thumbnailer -p winthumb
	VITRINE_SETUP_PAYLOAD=$(CURDIR)/$(WIN_DIR) $(CARGO) build --release --target $(WIN_TARGET) -p setup

VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
DIST    := target/dist

# Everything for a GitHub release in target/dist, with SHA256SUMS.
release: lint test deb windows
	rm -rf $(DIST) && mkdir -p $(DIST)
	cp target/debian/vitrine_$(VERSION)-1_amd64.deb $(DIST)/
	cp $(WIN_DIR)/vitrine-setup.exe $(DIST)/vitrine-$(VERSION)-setup.exe
	cp $(WIN_DIR)/vitrine.exe $(DIST)/vitrine-$(VERSION)-portable.exe
	cd $(DIST) && sha256sum * > SHA256SUMS && cat SHA256SUMS

# Regenerate the Windows .ico from the SVG icon (needs librsvg2-bin, python3-pil).
icons:
	python3 tools/make-icon.py

# Forget cached (and failed) thumbnails so Nautilus regenerates them.
refresh-thumbnails:
	rm -rf $(HOME)/.cache/thumbnails/*/ $(HOME)/.cache/thumbnails/fail
	-nautilus -q

clean:
	$(CARGO) clean
