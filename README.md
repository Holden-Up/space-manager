# Space Manager

A small Windows app that shows what's filling your disk and helps you get space back without breaking anything.

- **Scan** a drive or a folder. Biggest items come first.
- **See what each thing is**: temp files, browser and shader caches, crash dumps, downloads, old installers, large videos and ISOs, build folders, installed apps, your files, and Windows itself.
- **Free space safely.** Each item gets a tier that decides what you can do with it:

| Tier | What it covers | What you can do |
|---|---|---|
| Safe to clean | Temp files, caches, crash dumps | Move to the Recycle Bin, or delete permanently if you choose |
| To review | Downloads, old installers, large videos and ISOs, build folders, your files | Move to the Recycle Bin, or delete permanently, after you confirm |
| Uninstall only | Folders that belong to an installed app | Uninstall, from the Files list or the Apps tab, using the app's own uninstaller. The folder is never deleted directly. |
| Protected | Windows, Program Files, ProgramData, the page and hibernation files | Look only |
| Other | Folders the app doesn't recognise (app data, other drives, tool folders) | Move to the Recycle Bin after a warning; never permanently |

## How it keeps things from breaking

Every delete passes one safety check (`src/safety.rs`) first. An item is left out, with the reason shown, if:

- it's Protected, or part of an installed app;
- it contains anything like that, or a folder the scan couldn't read;
- a running program has it open (checked with the Windows Restart Manager);
- it's a "N small files" summary row (open the folder to choose files).

Then:

- **Recycle Bin by default.** The Delete button skips the Recycle Bin, after a confirmation. It is offered for Safe and Review items only; unrecognised folders can only be recycled.
- **Too big for the Recycle Bin?** Windows asks before deleting it for good.
- **Links are never followed.** Symlinks and junctions are shown as links, and only the link itself is removed.
- **Everything is logged** to `%LOCALAPPDATA%\SpaceManager\actions.log` (time, action, result, size, path).
- **No admin needed.** "Restart as administrator" lets it read system folders it otherwise can't.

## Run it

Copy `space-manager.exe` anywhere and double-click it. There's nothing to install.

From a terminal you can also print the 20 largest items in a folder:

```
space-manager.exe --scan "C:\Users\you\Downloads"
```

## Footprint

Measured on Windows 11 with the release build:

- **Program file:** 3.5 MB. It uses the Segoe UI font already on Windows and bundles none.
- **Scan speed:** `C:\Program Files` (173,000 files, 46 GB) took 1.8 s.
- **Memory while idle:** about 68 MB working set. Most of it is likely the graphics driver's OpenGL setup. Scan results add roughly 40 bytes per item.
- **CPU:** the window redraws only when you use it, and 10 times a second while a scan runs.

## Build

From Fedora (WSL or native):

```bash
sudo dnf install -y mingw64-gcc mingw64-winpthreads-static
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
# -> target/x86_64-pc-windows-gnu/release/space-manager.exe
```

On Windows with Rust installed, run `cargo build --release`.

## Test

```bash
cargo test                                      # logic, on Linux
cargo test --target x86_64-pc-windows-gnu       # the same plus Windows APIs; WSL runs the .exe
cargo test --target x86_64-pc-windows-gnu recycles_a_temp_file -- --ignored
                                                # really recycles one small test file
```

## Layout

| Path | What it does |
|---|---|
| `src/scan/` | Parallel folder walk and the compact size tree |
| `src/classify.rs` | Path rules, which give each item a category and a tier |
| `src/apps.rs` | Installed apps from the registry, and parsing uninstall commands |
| `src/safety.rs` | The safety check every delete goes through |
| `src/actions/` | Recycle Bin, in-use check, uninstaller launch, drive space, action log |
| `src/model.rs` | Numbers for the window (drive bar, rows, headline), with no drawing code |
| `src/ui/` | The egui window (light and dark follow Windows) |
