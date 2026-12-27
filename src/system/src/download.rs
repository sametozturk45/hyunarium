//! Files from the internet, fetched with curl. Requests carry nothing about the user.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use crate::command;
use crate::error::{Error, Refusal, Result};

const LARGEST_FILE_BYTES: &str = "104857600";

/// Downloads over https. The target only appears once the file is complete.
pub fn fetch(address: &str, target: &Path) -> Result<()> {
    static NEXT_NUMBER: AtomicU32 = AtomicU32::new(0);
    if !address.starts_with("https://") {
        return Err(Error::Refused(Refusal::InvalidName(address.to_owned())));
    }
    let directory = target.parent().unwrap_or(target);
    fs::create_dir_all(directory).map_err(|error| Error::io(directory, &error))?;
    let number = NEXT_NUMBER.fetch_add(1, Ordering::Relaxed);
    let partial = target.with_extension(format!("part{}-{number}", std::process::id()));
    let result = command::run(
        "curl",
        &[
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--max-time",
            "90",
            "--max-filesize",
            LARGEST_FILE_BYTES,
            "--output",
            &partial.to_string_lossy(),
            "--",
            address,
        ],
    )
    .and_then(|_| fs::rename(&partial, target).map_err(|error| Error::io(target, &error)));
    if result.is_err() {
        let _ = fs::remove_file(&partial);
    }
    result
}

/// Whether a file is missing or was downloaded longer ago.
pub fn is_older_than(path: &Path, age: Duration) -> bool {
    path.metadata()
        .and_then(|metadata| metadata.modified())
        .map_or(true, |modified| modified.elapsed().is_ok_and(|elapsed| elapsed > age))
}
