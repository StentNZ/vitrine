//! `vitrine-thumbnailer -s SIZE INPUT OUTPUT`
//!
//! Invoked by GNOME/Nautilus (via `/usr/share/thumbnailers/vitrine.thumbnailer`)
//! for every `.3mf` file. Writes a PNG to OUTPUT; a non-zero exit tells the file
//! manager to mark the file as failed instead of retrying it.

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use thumbnailer::thumbnail;

const DEFAULT_SIZE: u32 = 256;
/// Nautilus asks for at most 1024 (xx-large); guard against absurd requests.
const MAX_SIZE: u32 = 2048;

const USAGE: &str = "\
Usage: vitrine-thumbnailer [-s SIZE] [--render] INPUT OUTPUT

Writes a PNG preview of the 3MF file INPUT to OUTPUT.

Options:
  -s, --size SIZE  maximum width/height in pixels (default 256)
      --render     ignore the embedded slicer preview, always draw the model
  -h, --help       show this help
  -V, --version    show version";

#[derive(Debug)]
struct Args {
    size: u32,
    force_render: bool,
    input: PathBuf,
    output: PathBuf,
}

fn parse_args() -> Result<Option<Args>> {
    use lexopt::prelude::*;

    let mut size = DEFAULT_SIZE;
    let mut force_render = false;
    let mut positional = Vec::new();
    let mut parser = lexopt::Parser::from_env();
    while let Some(arg) = parser.next()? {
        match arg {
            Short('s') | Long("size") => {
                size = parser.value()?.parse()?;
                if size == 0 || size > MAX_SIZE {
                    bail!("size must be between 1 and {MAX_SIZE}");
                }
            }
            Long("render") => force_render = true,
            Short('h') | Long("help") => {
                println!("{USAGE}");
                return Ok(None);
            }
            Short('V') | Long("version") => {
                println!("vitrine-thumbnailer {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            Value(v) => positional.push(PathBuf::from(v)),
            _ => return Err(arg.unexpected().into()),
        }
    }
    let [input, output]: [PathBuf; 2] = positional
        .try_into()
        .map_err(|_| anyhow::anyhow!("expected INPUT and OUTPUT\n\n{USAGE}"))?;
    Ok(Some(Args {
        size,
        force_render,
        input,
        output,
    }))
}

fn run() -> Result<()> {
    let Some(args) = parse_args()? else {
        return Ok(());
    };
    let (img, source) = thumbnail::make(&args.input, args.size, args.force_render)?;
    log::info!(
        "{}: {source:?} {}x{}",
        args.input.display(),
        img.width(),
        img.height()
    );
    // The output path chosen by the file manager may lack a .png extension.
    img.save_with_format(&args.output, image::ImageFormat::Png)
        .with_context(|| format!("writing {}", args.output.display()))
}

fn main() -> ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("vitrine-thumbnailer: {e:#}");
            ExitCode::FAILURE
        }
    }
}
