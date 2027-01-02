//! Optional local bindings. Never install a log reader on an MCP transport.

use super::{Scope, Segment, archive_closed};
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use std::path::PathBuf;

#[pyfunction(name = "_archive_closed_log")]
pub fn write_segment(
    py: Python<'_>,
    path: PathBuf,
    data: &[u8],
    account: &str,
    project: &str,
) -> PyResult<()> {
    py.detach(|| archive_closed(&path, Scope { account, project }, data))?;
    Ok(())
}

type Positions = (Vec<(usize, usize)>, bool);

#[pyfunction(name = "_find_log_matches")]
pub fn find_matches(
    py: Python<'_>,
    archive: &[u8],
    query: &[u8],
    limit: usize,
    account: &str,
    project: &str,
) -> PyResult<Positions> {
    let result =
        py.detach(|| Segment::read(archive, Scope { account, project })?.find(query, limit))?;
    Ok((
        result
            .hits
            .into_iter()
            .map(|hit| (hit.line, hit.offset))
            .collect(),
        result.truncated,
    ))
}

#[pyfunction(name = "_recover_closed_log")]
pub fn recover<'py>(
    py: Python<'py>,
    archive: &[u8],
    account: &str,
    project: &str,
) -> PyResult<Bound<'py, PyBytes>> {
    let segment = py.detach(|| Segment::read(archive, Scope { account, project }))?;
    Ok(PyBytes::new(py, segment.original()))
}
