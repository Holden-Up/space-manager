// Release builds open no console window; `--scan` reattaches to the one it was started from.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::Path;
use std::time::Instant;

use space_manager::cli::top_n;
use space_manager::format::format_size;
use space_manager::scan::tree::ROOT;
use space_manager::scan::walker::{ScanProgress, resolve_root, scan};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 3 && args[1] == "--scan" {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
        let start = Instant::now();
        let progress = ScanProgress::default();
        let root = match resolve_root(&args[2]) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        };
        let tree = scan(Path::new(&root), &progress);
        println!(
            "{} in {} files, scanned in {:.1} s",
            format_size(tree.size(ROOT)),
            tree.files(ROOT),
            start.elapsed().as_secs_f64()
        );
        for (path, size) in top_n(&tree, 20) {
            println!("{:>10}  {path}", format_size(size));
        }
        return;
    }
    if let Err(e) = space_manager::ui::run() {
        eprintln!("Space Manager couldn't open its window: {e}");
    }
}
