use std::path::PathBuf;

use anyhow::Result;

use crate::{coverage::{FunctionInfo, LineResults, MarkerInfo}};

pub fn output(output: &mut impl std::io::Write, filepath: PathBuf, results: Vec<(FunctionInfo, LineResults)>) -> Result<()> {
    writeln!(output, "TN:")?;
    writeln!(output, "SF:{}", filepath.to_string_lossy())?;
    for (fn_info, line_results) in results.iter() {
        writeln!(output, "FN:{},{}", fn_info.start.0, fn_info.name)?;
        writeln!(output, "FNDA:{},{}", 1, fn_info.name)?;
        for (line_no, marker) in line_results {
            let count = match marker {
                None => 0,
                Some((marker_id, MarkerInfo::FullLine)) => 1,
                Some((marker_id, MarkerInfo::Markers(ms))) => 1,
            };
            writeln!(output, "DA:{},{}", line_no, count)?;
        }
    }
    writeln!(output, "end_of_record")?;

    Ok(())
}
