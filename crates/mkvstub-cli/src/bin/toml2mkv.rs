//! `toml2mkv`: build MKV files from mkvstub TOML specs.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::ExitCode,
};

use clap::Parser;
use miette::{Diagnostic, NamedSource, SourceSpan};
use mkvstub_cli::{Files, Output, WriteError, run};
use mkvstub_core::{BuildError, build, spec::Spec};
use thiserror::Error;

/// Build MKV files from mkvstub TOML specs. Each file is written next to
/// its spec, with `.toml` replaced by `.mkv`, so `a.mkv.toml` becomes
/// `a.mkv` and `spec.toml` becomes `spec.mkv`.
#[derive(Parser)]
#[command(version)]
struct Args {
    #[command(flatten)]
    files: Files,
}

/// Why a spec couldn't be built into a file.
#[derive(Debug, Error, Diagnostic)]
enum CliError {
    /// The spec couldn't be read.
    #[error("couldn't read {path:?}")]
    Read {
        /// The spec's path.
        path: PathBuf,
        /// Why not.
        source: io::Error,
    },
    /// The spec isn't valid TOML, or doesn't fit the spec format.
    ///
    /// The TOML error isn't the report's cause: its message would repeat
    /// the snippet the report already shows. Its message labels the span
    /// instead.
    #[error("couldn't parse {:?}", .spec.name())]
    Parse {
        /// The spec's text, to show where the problem is.
        #[source_code]
        spec: NamedSource<String>,
        /// Where the problem is, if known.
        #[label("{}", .error.message())]
        span: Option<SourceSpan>,
        /// The TOML error, boxed as it's large.
        error: Box<toml::de::Error>,
    },
    /// The spec is valid TOML, but can't be built.
    #[error("couldn't build {path:?}")]
    Build {
        /// The spec's path.
        path: PathBuf,
        /// Why not.
        source: BuildError,
    },
    /// The file couldn't be saved.
    #[error(transparent)]
    #[diagnostic(transparent)]
    Write(#[from] WriteError),
}

fn main() -> ExitCode {
    let args = Args::parse();
    run::<Args, _>(&args.files, default_output, convert)
}

/// The file's default path: the spec's, with a trailing `.toml` removed and
/// `.mkv` added unless the name then ends in it. A spec that already ends in
/// `.mkv` gets another, so it's never overwritten by its own output.
fn default_output(spec: &Path) -> PathBuf {
    let has = |path: &Path, extension: &str| {
        path.extension()
            .is_some_and(|found| found.eq_ignore_ascii_case(extension))
    };
    let stem = if has(spec, "toml") {
        spec.with_extension("")
    } else {
        spec.to_owned()
    };
    if has(&stem, "mkv") && stem != spec {
        return stem;
    }
    let mut name = stem.into_os_string();
    name.push(".mkv");
    name.into()
}

/// Reads one spec and writes its file.
fn convert(spec: &Path, output: Output) -> Result<(), CliError> {
    let text = fs::read_to_string(spec).map_err(|source| CliError::Read {
        path: spec.to_owned(),
        source,
    })?;
    let parsed = Spec::from_toml(&text).map_err(|error| CliError::Parse {
        span: error.span().map(SourceSpan::from),
        spec: NamedSource::new(spec.display().to_string(), text.clone()),
        error: Box::new(error),
    })?;
    let bytes = build(&parsed).map_err(|source| CliError::Build {
        path: spec.to_owned(),
        source,
    })?;
    Ok(output.write(&bytes)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outputs_replace_toml_with_mkv() {
        for (spec, file) in [
            ("a.mkv.toml", "a.mkv"),
            ("dir/a.mkv.toml", "dir/a.mkv"),
            ("spec.toml", "spec.mkv"),
            ("spec.TOML", "spec.mkv"),
            ("spec", "spec.mkv"),
            ("spec.txt", "spec.txt.mkv"),
            // Never the spec itself.
            ("odd.mkv", "odd.mkv.mkv"),
        ] {
            assert_eq!(default_output(Path::new(spec)), Path::new(file));
        }
    }
}
