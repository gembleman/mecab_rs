use crate::error::Error;
use crate::feature_match::{matches_every_feature, partial_match};
use crate::lattice::{MAX_NODE_COST, RETAINED_MIN_ENTRIES, shrink_over};

pub(crate) const MAX_STRETCH_COST_PER_CHAR: i32 = i16::MAX as i32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct StretchRun {
    pub(crate) start: u32,
    pub(crate) end: u32,
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Boundary {
    #[default]
    Any,
    Token,
    Inside,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoundaryKind {
    Token,
    Inside,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Constraint<'a> {
    Boundary {
        position: usize,
        kind: BoundaryKind,
    },
    Feature {
        start: usize,
        end: usize,
        pattern: &'a str,
    },
}

#[derive(Clone, Debug)]
pub struct Constraints<'t> {
    text: &'t str,
    items: Vec<Constraint<'t>>,
    stretches: Vec<StretchRun>,
    stretch_cost: i32,
}

impl<'t> Constraints<'t> {
    pub fn new(text: &'t str) -> Self {
        Self {
            text,
            items: Vec::new(),
            stretches: Vec::new(),
            stretch_cost: 0,
        }
    }

    pub fn text(&self) -> &'t str {
        self.text
    }

    pub fn as_slice(&self) -> &[Constraint<'t>] {
        &self.items
    }

    pub fn boundary(&mut self, position: usize, kind: BoundaryKind) -> Result<&mut Self, Error> {
        if self.is_interior(position) {
            self.check_character_boundary(position)?;
            self.push_boundary(position, kind);
        }
        Ok(self)
    }

    pub fn feature(
        &mut self,
        start: usize,
        end: usize,
        pattern: &'t str,
    ) -> Result<&mut Self, Error> {
        if self.is_effective_feature(start, end, pattern) {
            self.check_character_boundary(start)?;
            self.check_character_boundary(end.min(self.text.len()))?;
            self.push_feature(start, end, pattern);
        }
        Ok(self)
    }

    pub fn stretch(&mut self, start: usize, end: usize) -> Result<&mut Self, Error> {
        if let Some(run) = self.effective_stretch(start, end) {
            self.check_character_boundary(start)?;
            self.check_character_boundary(end)?;
            self.stretches.push(run);
        }
        Ok(self)
    }

    pub fn stretch_cost(&mut self, per_char: i32) -> Result<&mut Self, Error> {
        if !(0..=MAX_STRETCH_COST_PER_CHAR).contains(&per_char) {
            return Err(Error::InvalidStretchCost { cost: per_char });
        }
        self.stretch_cost = per_char;
        Ok(self)
    }

    pub(crate) fn stretch_runs(&self) -> &[StretchRun] {
        &self.stretches
    }

    pub(crate) fn per_char_cost(&self) -> i32 {
        self.stretch_cost
    }

    pub(crate) fn push_boundary(&mut self, position: usize, kind: BoundaryKind) {
        if self.is_interior(position) {
            debug_assert!(self.text.is_char_boundary(position));
            self.items.push(Constraint::Boundary { position, kind });
        }
    }

    pub(crate) fn push_feature(&mut self, start: usize, end: usize, pattern: &'t str) {
        if self.is_effective_feature(start, end, pattern) {
            let end = end.min(self.text.len());
            debug_assert!(self.text.is_char_boundary(start) && self.text.is_char_boundary(end));
            self.items.push(Constraint::Feature {
                start,
                end,
                pattern,
            });
        }
    }

    fn effective_stretch(&self, start: usize, end: usize) -> Option<StretchRun> {
        if start == 0 || start >= end || end > self.text.len() {
            return None;
        }
        Some(StretchRun {
            start: u32::try_from(start).ok()?,
            end: u32::try_from(end).ok()?,
        })
    }

    fn is_interior(&self, position: usize) -> bool {
        position != 0 && position < self.text.len()
    }

    fn is_effective_feature(&self, start: usize, end: usize, pattern: &str) -> bool {
        start < end.min(self.text.len()) && !pattern.contains('\0')
    }

    fn check_character_boundary(&self, position: usize) -> Result<(), Error> {
        if self.text.is_char_boundary(position) {
            Ok(())
        } else {
            Err(Error::PositionInsideCharacter { position })
        }
    }
}

#[derive(Default)]
pub(crate) struct ConstraintSet {
    boundary: Vec<Boundary>,
    next_boundary: Vec<u32>,
    feature_at: Vec<Option<u32>>,
    spans: Vec<(usize, usize)>,
    admits_every_feature: Vec<bool>,
    bytes: String,
    scratch: String,
}

impl ConstraintSet {
    pub(crate) fn load(&mut self, text_len: usize, constraints: &[Constraint<'_>]) {
        self.boundary.clear();
        self.next_boundary.clear();
        self.feature_at.clear();
        self.shrink_oversized(text_len);
        self.spans.clear();
        self.admits_every_feature.clear();
        self.bytes.clear();
        self.shrink_feature_storage(constraints);
        for constraint in constraints {
            match *constraint {
                Constraint::Boundary { position, kind } => {
                    debug_assert!(position != 0 && position < text_len);
                    let boundary = match kind {
                        BoundaryKind::Token => Boundary::Token,
                        BoundaryKind::Inside => Boundary::Inside,
                    };
                    self.set_boundary(text_len, position, boundary);
                }
                Constraint::Feature {
                    start,
                    end,
                    pattern,
                } => {
                    debug_assert!(start < end && end <= text_len);
                    self.set_feature(text_len, start, end, pattern);
                }
            }
        }
        if self.is_active() {
            self.set_boundary(text_len, 0, Boundary::Token);
            self.set_boundary(text_len, text_len, Boundary::Token);
            self.fill_next_boundary(text_len);
        }
    }

    pub(crate) fn next_token_boundary(&self, begin: usize) -> usize {
        self.next_boundary[begin] as usize
    }

    fn fill_next_boundary(&mut self, text_len: usize) {
        debug_assert!(u32::try_from(text_len).is_ok());
        self.next_boundary.resize(text_len + 1, 0);
        let mut next = text_len as u32;
        for position in (0..=text_len).rev() {
            self.next_boundary[position] = next;
            if self.boundary[position] == Boundary::Token {
                next = position as u32;
            }
        }
    }

    fn shrink_oversized(&mut self, text_len: usize) {
        let keep = RETAINED_MIN_ENTRIES.max(text_len.saturating_add(1));
        shrink_over(&mut self.boundary, keep);
        shrink_over(&mut self.next_boundary, keep);
        shrink_over(&mut self.feature_at, keep);
    }

    pub(crate) fn is_active(&self) -> bool {
        !self.boundary.is_empty()
    }

    pub(crate) fn is_token_boundary(&self, position: usize) -> bool {
        self.boundary_at(position) == Boundary::Token
    }

    pub(crate) fn is_inside_token(&self, position: usize) -> bool {
        self.boundary_at(position) == Boundary::Inside
    }

    pub(crate) fn feature_at(&self, begin: usize) -> Option<u32> {
        self.feature_at.get(begin).copied().flatten()
    }

    pub(crate) fn feature_str(&self, index: u32) -> &str {
        let (start, end) = self.spans[index as usize];
        &self.bytes[start..end]
    }

    pub(crate) fn admits(
        &mut self,
        begin: usize,
        end: usize,
        feature: impl FnOnce(&mut String),
    ) -> bool {
        if self.is_inside_token(end) {
            return false;
        }
        let Some(index) = self.feature_at(begin) else {
            return true;
        };
        if !self.is_token_boundary(begin) || !self.is_token_boundary(end) {
            return false;
        }
        if self.admits_every_feature[index as usize] {
            return true;
        }
        self.scratch.clear();
        feature(&mut self.scratch);
        partial_match(self.feature_str(index).as_bytes(), self.scratch.as_bytes())
    }

    fn boundary_at(&self, position: usize) -> Boundary {
        self.boundary.get(position).copied().unwrap_or_default()
    }

    fn set_boundary(&mut self, text_len: usize, position: usize, boundary: Boundary) {
        if self.boundary.is_empty() {
            self.boundary.resize(text_len + 1, Boundary::Any);
        }
        self.boundary[position] = boundary;
    }

    fn shrink_feature_storage(&mut self, constraints: &[Constraint<'_>]) {
        let (count, byte_total) = constraints.iter().fold(
            (0usize, 0usize),
            |(count, bytes), constraint| match *constraint {
                Constraint::Feature { pattern, .. } => {
                    (count + 1, bytes.saturating_add(pattern.len()))
                }
                Constraint::Boundary { .. } => (count, bytes),
            },
        );
        shrink_over(&mut self.spans, RETAINED_MIN_ENTRIES.max(count));
        shrink_over(
            &mut self.admits_every_feature,
            RETAINED_MIN_ENTRIES.max(count),
        );
        let keep_bytes = RETAINED_MIN_ENTRIES.max(byte_total);
        if self.bytes.capacity() > keep_bytes {
            self.bytes.shrink_to(keep_bytes);
        }
        if self.scratch.capacity() > RETAINED_MIN_ENTRIES {
            self.scratch.clear();
            self.scratch.shrink_to(RETAINED_MIN_ENTRIES);
        }
    }

    fn set_feature(&mut self, text_len: usize, begin: usize, end: usize, feature: &str) {
        if self.feature_at.is_empty() {
            self.feature_at.resize(text_len + 1, None);
        }
        self.set_boundary(text_len, begin, Boundary::Token);
        self.set_boundary(text_len, end, Boundary::Token);
        for inside in begin + 1..end {
            self.set_boundary(text_len, inside, Boundary::Inside);
        }
        let start = self.bytes.len();
        self.bytes.push_str(feature);
        self.spans.push((start, self.bytes.len()));
        self.admits_every_feature
            .push(matches_every_feature(feature.as_bytes()));
        self.feature_at[begin] = Some((self.spans.len() - 1) as u32);
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Extension {
    pub(crate) end: usize,
    pub(crate) cost: i32,
}

#[derive(Default)]
pub(crate) struct ExtensionSet {
    run_end: Vec<u32>,
    char_prefix: Vec<u32>,
    per_char: i32,
    dropped_lines: u64,
}

impl ExtensionSet {
    pub(crate) fn load(&mut self, text: &str, runs: &[StretchRun], per_char: i32) {
        debug_assert!((0..=MAX_STRETCH_COST_PER_CHAR).contains(&per_char));
        self.run_end.clear();
        self.char_prefix.clear();
        self.shrink_oversized(text.len());
        self.per_char = per_char;
        if runs.is_empty() {
            return;
        }
        self.fill_char_prefix(text);
        self.run_end.resize(text.len() + 1, 0);
        for run in runs {
            let end = &mut self.run_end[run.start as usize];
            *end = (*end).max(run.end);
        }
        if self.union_cost() > i64::from(MAX_NODE_COST / 2) {
            self.run_end.clear();
            self.char_prefix.clear();
            self.dropped_lines += 1;
        }
    }

    pub(crate) fn offer_at(&self, position: usize) -> Option<Extension> {
        let end = *self.run_end.get(position)?;
        if end == 0 {
            return None;
        }
        let chars = self.char_prefix[end as usize] - self.char_prefix[position];
        Some(Extension {
            end: end as usize,
            cost: self.per_char.wrapping_mul(chars as i32),
        })
    }

    pub(crate) fn dropped_lines(&self) -> u64 {
        self.dropped_lines
    }

    fn fill_char_prefix(&mut self, text: &str) {
        const CONTINUATION_MASK: u8 = 0xC0;
        const CONTINUATION_TAG: u8 = 0x80;
        let mut chars = 0u32;
        self.char_prefix.push(chars);
        for &byte in text.as_bytes() {
            chars += u32::from(byte & CONTINUATION_MASK != CONTINUATION_TAG);
            self.char_prefix.push(chars);
        }
    }

    fn union_cost(&self) -> i64 {
        let mut covered = 0usize;
        let mut chars = 0u64;
        for (start, &end) in self.run_end.iter().enumerate() {
            let end = end as usize;
            if end > covered.max(start) {
                let from = covered.max(start);
                chars += u64::from(self.char_prefix[end] - self.char_prefix[from]);
                covered = end;
            }
        }
        let cost = chars.saturating_mul(u64::from(self.per_char.unsigned_abs()));
        i64::try_from(cost).unwrap_or(i64::MAX)
    }

    fn shrink_oversized(&mut self, text_len: usize) {
        let keep = RETAINED_MIN_ENTRIES.max(text_len.saturating_add(1));
        shrink_over(&mut self.run_end, keep);
        shrink_over(&mut self.char_prefix, keep);
    }
}
