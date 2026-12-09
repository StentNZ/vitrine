# Vitrine

Быстрый просмотр 3D-моделей в Ubuntu/GNOME и Windows, без настроек. Сейчас — 3MF
(проекты Bambu Studio, OrcaSlicer, PrusaSlicer, Cura и экспорт из CAD); STL, STEP и
другие форматы — в планах.

- **Значки в Nautilus и Проводнике Windows.** Для каждого `.3mf` показывается превью: картинка, которую
  сохранил слайсер (Bambu Studio, OrcaSlicer, PrusaSlicer, Cura), а если её нет
  (экспорт из CAD) — модель, нарисованная программно.
- **Быстрый просмотр.** Двойной клик открывает окно с 3D-моделью. Мышь: левая кнопка —
  вращение, правая/средняя или Shift+левая — сдвиг, колесо или щипок — масштаб,
  двойной клик — исходный вид. **Esc**, **Пробел**, **Q** или **Ctrl+W** закрывают окно.

## Скачать

Готовые сборки — на странице [Releases](https://github.com/StentNZ/vitrine/releases):

| Файл | Для чего |
|---|---|
| `vitrine_<версия>-1_amd64.deb` | Ubuntu 24.10+: `sudo apt install ./vitrine_*.deb`, затем `nautilus -q` |
| `vitrine-<версия>-setup.exe` | Windows 10/11: установщик (просмотрщик + миниатюры в Проводнике) |
| `vitrine-<версия>-portable.exe` | Windows: только просмотрщик, без установки |

## Сборка на Linux

Нужны Rust (через [rustup](https://rustup.rs)) и dev-пакеты GTK:

```bash
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev
```

### .deb-пакет (рекомендуется)

```bash
cargo install cargo-deb
make deb
sudo apt install ./target/debian/vitrine_*.deb
make refresh-thumbnails
```

Удаление: `sudo apt remove vitrine`.

### Для разработки

```bash
make build
sudo make install          # в /usr/local
make refresh-thumbnails
```

Удаление: `sudo make uninstall`.

> Thumbnailer должен лежать внутри `/usr`: GNOME запускает его в песочнице bubblewrap,
> где видно только `/usr`. Поэтому установка в `~/.local` не работает.

## Windows

Тот же просмотрщик в обычном окне Windows (winit + OpenGL 3.3 через WGL) и обработчик
миниатюр для Проводника (COM-DLL `IThumbnailProvider`). Управление то же; дополнительно
**Ctrl+O** или клик по пустому окну открывает файл, файлы можно перетаскивать в окно.
Размер модели и число треугольников показываются в заголовке.

Нужны Rust (`winget install Rustlang.Rustup`) и один из линкеров:

- MinGW-w64 для тулчейна `x86_64-pc-windows-gnu`:
  `winget install BrechtSanders.WinLibs.POSIX.UCRT`. Встроенного в Rust линкера мало:
  без настоящих `dlltool`/`as` exe собирается, но падает при запуске;
- или Visual Studio Build Tools (C++) для тулчейна MSVC.

```powershell
.\windows\package.ps1           # target\dist: vitrine-<версия>-portable.exe и -setup.exe
```

- `vitrine-<версия>-portable.exe` — просмотрщик, работает сам по себе, без установки;
- `vitrine-<версия>-setup.exe` — установщик всего комплекта в одном файле (просмотрщик,
  миниатюры для Проводника, CLI `vitrine-thumbnailer`). Спрашивает подтверждение, `--quiet` —
  тихая установка. Программа появляется в «Параметры → Приложения» и удаляется оттуда
  (или `uninstall.exe --uninstall [--quiet]` в папке установки). Повторный запуск обновляет
  установленную версию, даже если просмотрщик открыт.

Windows-версию можно собрать и на Linux (кросс-компиляция через MinGW-w64):

```bash
rustup target add x86_64-pc-windows-gnu
sudo apt install mingw-w64
make windows    # target/x86_64-pc-windows-gnu/release: vitrine.exe, vitrine-setup.exe, ...
make release    # lint, тесты, .deb и Windows-файлы в target/dist + SHA256SUMS
```

Значок: исходник — `data/icons/io.github.stentnz.Vitrine.svg`; после его правки
`make icons` пересобирает `data/icons/vitrine.ico` для Windows (нужны `librsvg2-bin` и
`python3-pil`).

Для разработки на Windows то же самое скриптами:

```powershell
.\windows\build.ps1             # target\release\vitrine.exe, vitrine_thumbs.dll, vitrine-thumbnailer.exe
.\windows\install.ps1 -RefreshThumbnails
```

Установка — для текущего пользователя, без прав администратора: файлы в
`%LOCALAPPDATA%\Programs\Vitrine`, обработчик миниатюр и пункт «Открыть с помощью» в
`HKCU\Software\Classes`, ярлык в меню «Пуск». Встроенный обработчик 3MF от Microsoft
перекрывается только для этого пользователя. Программой по умолчанию Windows разрешает
выбрать только вручную: ПКМ по `.3mf` → «Открыть с помощью» → «Vitrine» → «Всегда».
`-RefreshThumbnails` очищает кэш миниатюр и перезапускает Проводник.

> После **первой** установки нужно выйти из системы и войти снова (или перезагрузиться):
> изолированный процесс, в котором Проводник строит миниатюры, не видит COM-классы,
> зарегистрированные в HKCU в текущем сеансе, и до повторного входа отвечает
> `REGDB_E_CLASSNOTREG`. Обновление уже установленной DLL этого не требует.

Удаление: «Параметры → Приложения» или `.\windows\uninstall.ps1` — миниатюры Microsoft возвращаются.

## Устройство

| Крейт | Что делает |
|---|---|
| `crates/threemf` | Чтение 3MF: OPC/ZIP, потоковый разбор XML, компоненты и `p:path`, цвета `basematerials`/`colorgroup` и филаментов Bambu/Orca, покраска, встроенные превью. Лимиты против вредных файлов. Части модели разбираются параллельно. |
| `crates/render` | Программный z-buffer-растеризатор для превью (без GPU и дисплея), сглаживание 2×. |
| `crates/thumbnailer` | `vitrine-thumbnailer -s SIZE INPUT OUTPUT` по спецификации freedesktop; библиотека `thumbnail` общая с Windows. |
| `crates/viewer` | `vitrine`: на Linux GTK4 + libadwaita (`window.rs`), на Windows winit + glutin (`win.rs`). Камера, подготовка меша и OpenGL-рендер (glow, MSAA 4×) общие. |
| `crates/winthumb` | `vitrine_thumbs.dll` — миниатюры для Проводника Windows (`IThumbnailProvider` + `IInitializeWithStream`). На других ОС пустой. |
| `crates/setup` | `vitrine-setup.exe` — установщик для Windows; бинарники встраиваются при сборке (`windows\package.ps1`). |

`unsafe` есть только там, где без него нельзя: `crates/viewer/src/gl.rs` (вызовы
OpenGL), `crates/viewer/src/win.rs` (диалог открытия и окно ошибки Win32) и
`crates/winthumb` (COM), `crates/setup/src/shell.rs` (ярлык, окна сообщений). Остальные крейты объявляют `#![forbid(unsafe_code)]`.

Порядок выбора превью: `Metadata/plate_1.png` (Bambu/Orca) → `Metadata/thumbnail.png`
(Prusa/Cura) → thumbnail из `_rels/.rels`. Картинки из `Auxiliaries/` не используются:
у моделей с MakerWorld это рекламные обложки, на которых самой модели часто не видно.

## Проверки

```bash
make lint test
# прогон по папке с реальными файлами:
THREEMF_CORPUS=~/Downloads cargo test -p threemf --release -- --ignored corpus
# превью вручную:
target/release/vitrine-thumbnailer -s 256 model.3mf /tmp/out.png      # встроенное превью
target/release/vitrine-thumbnailer -s 256 --render model.3mf /tmp/out.png  # всегда рисовать
RUST_LOG=debug target/release/vitrine-thumbnailer ...                   # время разбора/рендера
```

## Ограничения

- Цвета проектов Bambu/Orca берутся из их конфигов: `filament_colour` из
  `Metadata/project_settings.config` и экструдер объекта или детали из
  `Metadata/model_settings.config`. Покраска (`paint_color`) учитывается по
  треугольникам: каждому достаётся цвет, занимающий большую часть его площади,
  мелкие детали внутри одного треугольника теряются. Модификаторы и отрицательные
  объёмы не рисуются. Цвета филамента PrusaSlicer пока не поддерживаются, но его
  покраска (`mmu_segmentation`) читается.
- Для проектов с несколькими столами программный рендер показывает все объекты сразу,
  а встроенное превью — только первый стол.
- Нарезанные `.gcode.3mf` показываются, только если в них есть превью.

## Лицензия

[Apache License 2.0](LICENSE). © 2026 STNG, см. также [NOTICE](NOTICE).
