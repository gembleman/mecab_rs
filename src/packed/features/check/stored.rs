use sha2::{Digest, Sha256};

use super::{Checked, Counts, check_specs, read_layout};
use crate::Error;
use crate::PassedChecks;
use crate::packed::reader::Source;
use crate::passed_checks::CheckKey;

const VALIDATOR_REVISION: u32 = 2;
const WORD_BYTES: usize = 8;

pub(super) fn start_words(counts: &Counts) -> usize {
    if counts.record_count == 0 {
        0
    } else {
        counts.records as usize / 64 + 2
    }
}

fn section_key(source: &Source, section: usize) -> Result<CheckKey, Error> {
    let mut hasher = Sha256::new();
    hasher.update(VALIDATOR_REVISION.to_le_bytes());
    hasher.update((source.section_length(section) as u64).to_le_bytes());
    source.chunks(
        section,
        1,
        |_, bytes| {
            hasher.update(bytes);
            true
        },
        "the feature section cannot be digested",
    )?;
    Ok(hasher.finalize().into())
}

fn restore(source: &Source, section: usize, passed: &[u8]) -> Option<Checked> {
    let layout = read_layout(source, section).ok()?;
    let specs = check_specs(source, section, &layout).ok()?;
    let (words, rest) = passed.as_chunks::<WORD_BYTES>();
    if !rest.is_empty() || words.len() != start_words(&layout.counts) {
        return None;
    }
    Some(Checked {
        records: layout.counts.records as usize,
        starts: words.iter().map(|&word| u64::from_le_bytes(word)).collect(),
        layout,
        specs,
    })
}

pub(super) fn check_once(
    source: &Source,
    section: usize,
    passed: &dyn PassedChecks,
    check_fully: fn(&Source, usize) -> Result<Checked, Error>,
) -> Result<Checked, Error> {
    let key = section_key(source, section)?;
    let restored = passed
        .load(&key)
        .and_then(|bytes| restore(source, section, &bytes));
    if let Some(checked) = restored {
        return Ok(checked);
    }
    let checked = check_fully(source, section)?;
    let unchanged = section_key(source, section).is_ok_and(|now| now == key);
    if unchanged {
        let bytes: Vec<u8> = checked
            .starts
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        passed.store(&key, &bytes);
    }
    Ok(checked)
}
