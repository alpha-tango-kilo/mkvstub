//! `mkv2toml`: turn MKV files into mkvstub TOML specs.

use std::{
    error::Error,
    ffi::OsString,
    fs::File,
    io::{self, BufReader, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use clap::{CommandFactory, Parser, error::ErrorKind};
use mkvstub_core::{
    read::{Options, ReadError, read},
    spec::SCHEMA_URL,
};
use thiserror::Error;

/// Turn MKV files into mkvstub TOML specs. Each spec is written next to its
/// file, as `<file>.toml`. Whatever a spec can't describe is left out, with
/// a warning on standard error.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// The MKV files to read.
    #[arg(required = true)]
    files: Vec<PathBuf>,
    /// Where to write the spec, or `-` for standard output. Only for a
    /// single file.
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Replace spec files that already exist.
    #[arg(short = 'f', long)]
    overwrite: bool,
    /// Leave out the tags muxers add on their own: mkvmerge's statistics
    /// tags (`BPS`, `DURATION`, `NUMBER_OF_FRAMES`, `NUMBER_OF_BYTES` and
    /// `_STATISTICS_*`), and ffmpeg's `ENCODER` and track `DURATION` tags.
    #[arg(long)]
    skip_statistics: bool,
}

/// Where a spec goes.
enum Output {
    /// A file, and whether to replace it if it exists.
    File(PathBuf, bool),
    /// Standard output.
    Stdout,
}

/// Why a file couldn't be turned into a spec.
#[derive(Debug, Error)]
enum CliError {
    /// The file couldn't be opened.
    #[error("couldn't open {path:?}")]
    Open {
        /// The file.
        path: PathBuf,
        /// Why not.
        source: io::Error,
    },
    /// The file couldn't be read as MKV.
    #[error("couldn't read {path:?}")]
    Read {
        /// The file.
        path: PathBuf,
        /// Why not.
        source: ReadError,
    },
    /// The spec couldn't be written as TOML.
    #[error("couldn't write the spec for {path:?} as TOML")]
    Toml {
        /// The file.
        path: PathBuf,
        /// Why not.
        source: toml::ser::Error,
    },
    /// The spec file exists, and overwriting it wasn't asked for.
    #[error("{0:?} already exists (use --overwrite to replace it)")]
    Exists(PathBuf),
    /// The spec couldn't be saved.
    #[error("couldn't write {path:?}")]
    Write {
        /// The spec's path.
        path: PathBuf,
        /// Why not.
        source: io::Error,
    },
}

fn main() -> ExitCode {
    let args = Args::parse();
    if args.output.is_some() && args.files.len() > 1 {
        Args::command()
            .error(
                ErrorKind::ArgumentConflict,
                "--output can only be given with a single file",
            )
            .exit();
    }
    let mut status = ExitCode::SUCCESS;
    for file in &args.files {
        let output = match &args.output {
            Some(path) if path.as_os_str() == "-" => Output::Stdout,
            Some(path) => Output::File(path.clone(), args.overwrite),
            None => Output::File(default_output(file), args.overwrite),
        };
        let options = Options {
            skip_statistics: args.skip_statistics,
        };
        if let Err(err) = convert(file, output, options) {
            eprintln!("error: {}", message(&err));
            status = ExitCode::FAILURE;
        }
    }
    status
}

/// The spec's default path: the file's, with `.toml` added.
fn default_output(file: &Path) -> PathBuf {
    let mut name = OsString::from(file);
    name.push(".toml");
    name.into()
}

/// Reads one file and writes its spec.
fn convert(
    file: &Path,
    output: Output,
    options: Options,
) -> Result<(), CliError> {
    let opened = File::open(file).map_err(|source| CliError::Open {
        path: file.to_owned(),
        source,
    })?;
    let reading = read(BufReader::new(opened), options).map_err(|source| {
        CliError::Read {
            path: file.to_owned(),
            source,
        }
    })?;
    for warning in &reading.warnings {
        eprintln!("warning: {}: {}", file.display(), message(warning));
    }
    let spec = reading.spec.to_toml().map_err(|source| CliError::Toml {
        path: file.to_owned(),
        source,
    })?;
    // Editors such as Taplo and Tombi find the schema from this line.
    let toml = format!("#:schema {SCHEMA_URL}\n\n{spec}");
    match output {
        Output::Stdout => print!("{toml}"),
        Output::File(path, overwrite) => {
            let file = if overwrite {
                File::create(&path)
            } else {
                File::create_new(&path)
            };
            file.and_then(|mut file| file.write_all(toml.as_bytes()))
                .map_err(|source| match source.kind() {
                    io::ErrorKind::AlreadyExists => CliError::Exists(path),
                    _ => CliError::Write { path, source },
                })?;
        },
    }
    Ok(())
}

/// An error message including its whole chain of causes.
fn message(err: &dyn Error) -> String {
    let mut message = err.to_string();
    let mut source = err.source();
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    message
}
