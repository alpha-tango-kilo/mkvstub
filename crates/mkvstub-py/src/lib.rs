//! Python bindings for mkvstub (`mkvstub._core`).
//!
//! Specs cross the boundary as plain dicts with the same shape as a TOML
//! spec, so Python and TOML share one schema and one set of defaults.

use std::error::Error;

use mkvstub_core::{
    BuildError,
    resolve::{ResolveError, check, resolve},
    spec::Spec,
};
use pyo3::{
    create_exception, exceptions::PyValueError, prelude::*, types::PyBytes,
};

create_exception!(
    _core,
    MkvstubError,
    PyValueError,
    "A spec that can't be built."
);
create_exception!(
    _core,
    UnsupportedCodecError,
    MkvstubError,
    "A codec mkvstub recognises but can't build."
);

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

fn resolve_err(err: &ResolveError) -> PyErr {
    match err {
        ResolveError::Unsupported { .. } => {
            UnsupportedCodecError::new_err(message(err))
        },
        _ => MkvstubError::new_err(message(err)),
    }
}

fn build_err(err: &BuildError) -> PyErr {
    match err {
        BuildError::Resolve(err) => resolve_err(err),
        BuildError::Write(_) => MkvstubError::new_err(message(err)),
    }
}

/// Converts a spec dict, reporting malformed input as `MkvstubError`.
fn spec(dict: &Bound<'_, PyAny>) -> PyResult<Spec> {
    pythonize::depythonize(dict)
        .map_err(|err| MkvstubError::new_err(format!("invalid spec: {err}")))
}

/// Checks a spec dict without building it. An incomplete spec, one still
/// missing its video track, passes unless `complete` is set.
#[pyfunction]
fn validate(spec_dict: &Bound<'_, PyAny>, complete: bool) -> PyResult<()> {
    let spec = spec(spec_dict)?;
    let result = if complete {
        resolve(&spec).map(drop)
    } else {
        check(&spec)
    };
    result.map_err(|err| resolve_err(&err))
}

/// Builds the MKV file a spec dict describes.
#[pyfunction]
fn build<'py>(
    py: Python<'py>,
    spec_dict: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyBytes>> {
    let bytes = mkvstub_core::build(&spec(spec_dict)?)
        .map_err(|err| build_err(&err))?;
    Ok(PyBytes::new(py, &bytes))
}

/// Writes a spec dict as TOML.
#[pyfunction]
fn to_toml(spec_dict: &Bound<'_, PyAny>) -> PyResult<String> {
    spec(spec_dict)?
        .to_toml()
        .map_err(|err| MkvstubError::new_err(message(&err)))
}

/// Parses a TOML spec into a spec dict.
#[pyfunction]
fn from_toml<'py>(py: Python<'py>, text: &str) -> PyResult<Bound<'py, PyAny>> {
    let spec = Spec::from_toml(text)
        .map_err(|err| MkvstubError::new_err(message(&err)))?;
    pythonize::pythonize(py, &spec)
        .map_err(|err| MkvstubError::new_err(err.to_string()))
}

/// The native part of mkvstub.
#[pymodule]
fn _core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("MkvstubError", m.py().get_type::<MkvstubError>())?;
    m.add(
        "UnsupportedCodecError",
        m.py().get_type::<UnsupportedCodecError>(),
    )?;
    m.add_function(wrap_pyfunction!(validate, m)?)?;
    m.add_function(wrap_pyfunction!(build, m)?)?;
    m.add_function(wrap_pyfunction!(to_toml, m)?)?;
    m.add_function(wrap_pyfunction!(from_toml, m)?)?;
    Ok(())
}
