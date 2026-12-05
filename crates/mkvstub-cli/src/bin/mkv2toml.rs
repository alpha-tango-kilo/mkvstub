//! `mkv2toml`: turn MKV files into mkvstub TOML specs.

use std::{
    ffi::OsString,
    fs::File,
    io::{self, BufReader},
    path::{Path, PathBuf},
    process::ExitCode,
};

use clap::Parser;
use miette::Diagnostic;
use mkvstub_cli::{Files, Output, WriteError, run, warn};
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
    #[command(flatten)]
    files: Files,
    /// Leave out the tags muxers add on their own: mkvmerge's statistics
    /// tags (`BPS`, `DURATION`, `NUMBER_OF_FRAMES`, `NUMBER_OF_BYTES` and
    /// `_STATISTICS_*`), and ffmpeg's `ENCODER` and track `DURATION` tags.
    #[arg(long)]
    skip_statistics: bool,
}

/// Why a file couldn't be turned into a spec.
#[derive(Debug, Error, Diagnostic)]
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
    /// The spec couldn't be saved.
    #[error(transparent)]
    #[diagnostic(transparent)]
    Write(#[from] WriteError),
}

fn main() -> ExitCode {
    let args = Args::parse();
    let options = Options {
        skip_statistics: args.skip_statistics,
    };
    run::<Args, _>(&args.files, default_output, |file, output| {
        convert(file, output, options)
    })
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
    for warning in reading.warnings {
        warn(file, warning);
    }
    let spec = reading.spec.to_toml().map_err(|source| CliError::Toml {
        path: file.to_owned(),
        source,
    })?;
    // Editors such as Taplo and Tombi find the schema from this line.
    let toml = format!("#:schema {SCHEMA_URL}\n\n{spec}");
    Ok(output.write(toml.as_bytes())?)
}
