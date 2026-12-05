//! What `mkv2toml` and `toml2mkv` share: they take the same files and
//! output flags, write their output the same way, and report errors and
//! warnings as miette diagnostics.

use std::{
    error::Error,
    fmt,
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use clap::{Args, CommandFactory, error::ErrorKind};
use miette::{Diagnostic, Report, Severity};
use thiserror::Error;

/// The files to convert, and where the output goes.
#[derive(Args)]
pub struct Files {
    /// The files to convert.
    #[arg(required = true)]
    pub files: Vec<PathBuf>,
    /// Where to write the output, or `-` for standard output. Only for a
    /// single file.
    #[arg(short, long)]
    pub output: Option<PathBuf>,
    /// Replace files that already exist.
    #[arg(short = 'f', long)]
    pub overwrite: bool,
}

/// Where one file's output goes.
pub enum Output {
    /// A file.
    File {
        /// The file's path.
        path: PathBuf,
        /// Whether to replace it if it exists.
        overwrite: bool,
    },
    /// Standard output.
    Stdout,
}

/// Output that couldn't be written.
#[derive(Debug, Error, Diagnostic)]
pub enum WriteError {
    /// The file exists, and overwriting it wasn't asked for.
    #[error("{0:?} already exists")]
    #[diagnostic(help("use --overwrite to replace it"))]
    Exists(PathBuf),
    /// The file couldn't be written.
    #[error("couldn't write {path:?}")]
    File {
        /// The file's path.
        path: PathBuf,
        /// Why not.
        source: io::Error,
    },
    /// Standard output couldn't be written.
    #[error("couldn't write to standard output")]
    Stdout(#[source] io::Error),
}

impl Output {
    /// Writes the output. A file that exists is only replaced when
    /// overwriting; the check is made as the file is created, so nothing
    /// can appear in between.
    pub fn write(self, bytes: &[u8]) -> Result<(), WriteError> {
        match self {
            Self::Stdout => io::stdout()
                .lock()
                .write_all(bytes)
                .map_err(WriteError::Stdout),
            Self::File { path, overwrite } => {
                let file = if overwrite {
                    File::create(&path)
                } else {
                    File::create_new(&path)
                };
                file.and_then(|mut file| file.write_all(bytes)).map_err(
                    |source| match source.kind() {
                        io::ErrorKind::AlreadyExists => {
                            WriteError::Exists(path)
                        },
                        _ => WriteError::File { path, source },
                    },
                )
            },
        }
    }
}

/// A warning about a file: the file, then the warning, whose causes are
/// the report's.
#[derive(Debug)]
struct FileWarning<W> {
    file: PathBuf,
    warning: W,
}

impl<W: Error> fmt::Display for FileWarning<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.file.display(), self.warning)
    }
}

impl<W: Error> Error for FileWarning<W> {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.warning.source()
    }
}

impl<W: Error> Diagnostic for FileWarning<W> {
    fn severity(&self) -> Option<Severity> {
        Some(Severity::Warning)
    }
}

/// Prints a warning about a file.
pub fn warn(file: &Path, warning: impl Error + Send + Sync + 'static) {
    let warning = FileWarning {
        file: file.to_owned(),
        warning,
    };
    eprintln!("{:?}", Report::new(warning));
}

/// Converts each file, writing its output where `files` says, or to
/// `default_output(file)`. A file that fails is reported and the rest are
/// still converted; the exit status is a failure if any failed. More than
/// one file with `--output` is a usage error.
pub fn run<C, E>(
    files: &Files,
    default_output: impl Fn(&Path) -> PathBuf,
    mut convert: impl FnMut(&Path, Output) -> Result<(), E>,
) -> ExitCode
where
    C: CommandFactory,
    E: Diagnostic + Send + Sync + 'static,
{
    if files.output.is_some() && files.files.len() > 1 {
        C::command()
            .error(
                ErrorKind::ArgumentConflict,
                "--output can only be given with a single file",
            )
            .exit();
    }
    let mut status = ExitCode::SUCCESS;
    for file in &files.files {
        let output = match &files.output {
            Some(path) if path.as_os_str() == "-" => Output::Stdout,
            Some(path) => Output::File {
                path: path.clone(),
                overwrite: files.overwrite,
            },
            None => Output::File {
                path: default_output(file),
                overwrite: files.overwrite,
            },
        };
        if let Err(err) = convert(file, output) {
            eprintln!("{:?}", Report::new(err));
            status = ExitCode::FAILURE;
        }
    }
    status
}
