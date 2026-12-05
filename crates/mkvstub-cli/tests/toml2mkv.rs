//! The `toml2mkv` command line: where files are written, and the round trip
//! with `mkv2toml`.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use mkvstub_core::{build, spec::Spec};

/// A small spec.
const SPEC: &str = "[[video]]\ncodec = \"avc\"\nwidth = 16\nheight = 16\n";

/// A fresh directory for one test.
fn directory(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("toml2mkv")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Writes [`SPEC`] into a directory.
fn spec(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, SPEC).unwrap();
    path
}

/// The file [`SPEC`] builds.
fn mkv() -> Vec<u8> {
    build(&Spec::from_toml(SPEC).unwrap()).unwrap()
}

fn run(binary: &str, args: &[&Path]) -> Output {
    Command::new(binary).args(args).output().unwrap()
}

fn toml2mkv(args: &[&Path]) -> Output {
    run(env!("CARGO_BIN_EXE_toml2mkv"), args)
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

#[test]
fn files_are_written_next_to_each_spec() {
    let dir = directory("next_to_each_spec");
    let a = spec(&dir, "a.mkv.toml");
    let b = spec(&dir, "b.toml");
    let output = toml2mkv(&[&a, &b]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(output.stdout.is_empty());
    for name in ["a.mkv", "b.mkv"] {
        assert_eq!(fs::read(dir.join(name)).unwrap(), mkv());
    }
}

#[test]
fn output_names_the_file() {
    let dir = directory("output_names_the_file");
    let a = spec(&dir, "a.toml");
    let file = dir.join("file.mkv");
    let output = toml2mkv(&[Path::new("--output"), &file, &a]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(fs::read(file).unwrap(), mkv());
    assert!(!dir.join("a.mkv").exists());
}

#[test]
fn a_dash_writes_to_standard_output() {
    let dir = directory("a_dash_writes_to_standard_output");
    let a = spec(&dir, "a.toml");
    let output = toml2mkv(&[Path::new("-o"), Path::new("-"), &a]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(output.stdout, mkv());
    assert!(!dir.join("a.mkv").exists());
}

#[test]
fn output_needs_a_single_file() {
    let dir = directory("output_needs_a_single_file");
    let a = spec(&dir, "a.toml");
    let b = spec(&dir, "b.toml");
    let output = toml2mkv(&[Path::new("-o"), Path::new("-"), &a, &b]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        stderr(&output)
            .contains("--output can only be given with a single file")
    );
    assert!(output.stdout.is_empty());
}

#[test]
fn specs_that_cant_be_built_dont_stop_the_others() {
    let dir = directory("specs_that_cant_be_built");
    let missing = dir.join("missing.toml");
    let invalid = dir.join("invalid.toml");
    fs::write(&invalid, "[[video]]\ncodec = \"avc\"\nwidht = 16\n").unwrap();
    let unsupported = dir.join("unsupported.toml");
    fs::write(&unsupported, "[[video]]\ncodec = \"vp9\"\n").unwrap();
    let a = spec(&dir, "a.toml");
    let output = toml2mkv(&[&missing, &invalid, &unsupported, &a]);
    assert_eq!(output.status.code(), Some(1));
    let messages = stderr(&output);
    assert!(messages.contains("couldn't read"), "{messages}");
    // The parse error points at the misspelt field.
    assert!(messages.contains("couldn't parse"), "{messages}");
    assert!(messages.contains("widht = 16"), "{messages}");
    assert!(messages.contains("unknown field `widht`"), "{messages}");
    assert!(messages.contains("vp9 is not supported"), "{messages}");
    assert_eq!(fs::read(dir.join("a.mkv")).unwrap(), mkv());
}

#[test]
fn existing_files_are_kept_unless_overwriting() {
    let dir = directory("existing_files_are_kept");
    let a = spec(&dir, "a.toml");
    let b = spec(&dir, "b.toml");
    let file = dir.join("a.mkv");
    fs::write(&file, "mine").unwrap();
    let output = toml2mkv(&[&a, &b]);
    assert_eq!(output.status.code(), Some(1));
    let messages = stderr(&output);
    assert!(messages.contains("already exists"), "{messages}");
    assert!(
        messages.contains("use --overwrite to replace it"),
        "{messages}"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "mine");
    // The other spec is still built.
    assert_eq!(fs::read(dir.join("b.mkv")).unwrap(), mkv());

    for flag in ["--overwrite", "-f"] {
        fs::write(&file, "mine").unwrap();
        let output = toml2mkv(&[Path::new(flag), &a]);
        assert!(output.status.success(), "{}", stderr(&output));
        assert_eq!(fs::read(&file).unwrap(), mkv());
    }
}

#[test]
fn mkv2toml_then_toml2mkv_gives_the_file_back() {
    let dir = directory("round_trip");
    let spec = r#"
        name = "Round trip"
        tags = { "TITLE-jpn" = "t" }
        [[video]]
        codec = "hevc"
        width = 64
        height = 64
        dv_profile = 8.1
        [[audio]]
        codec = "ac3"
        channel_layout = "3.0"
        lang = "pt-BR"
        [[subtitle]]
        codec = "ass"
        forced = true
        [[attachment]]
        name = "font.ttf"
        content_type = "font/ttf"
    "#;
    let original = build(&Spec::from_toml(spec).unwrap()).unwrap();
    let file = dir.join("a.mkv");
    fs::write(&file, &original).unwrap();
    let output = run(env!("CARGO_BIN_EXE_mkv2toml"), &[&file]);
    assert!(output.status.success(), "{}", stderr(&output));
    fs::remove_file(&file).unwrap();
    let output = toml2mkv(&[&dir.join("a.mkv.toml")]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(fs::read(file).unwrap(), original);
}
