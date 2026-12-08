use crate::usage::parser::ParsedEntry;

/// The rows an aggregate walks, read in place: a slice of rows, or of
/// references to rows kept in several lists, so combining providers' rows
/// copies none of them.
pub trait Rows<'a>: Copy {
    fn rows(self) -> impl Iterator<Item = &'a ParsedEntry>;
}

impl<'a> Rows<'a> for &'a [ParsedEntry] {
    fn rows(self) -> impl Iterator<Item = &'a ParsedEntry> {
        self.iter()
    }
}

impl<'a> Rows<'a> for &'a Vec<ParsedEntry> {
    fn rows(self) -> impl Iterator<Item = &'a ParsedEntry> {
        self.iter()
    }
}

impl<'a, const N: usize> Rows<'a> for &'a [ParsedEntry; N] {
    fn rows(self) -> impl Iterator<Item = &'a ParsedEntry> {
        self.iter()
    }
}

impl<'a> Rows<'a> for &'a [&'a ParsedEntry] {
    fn rows(self) -> impl Iterator<Item = &'a ParsedEntry> {
        self.iter().copied()
    }
}

impl<'a> Rows<'a> for &'a Vec<&'a ParsedEntry> {
    fn rows(self) -> impl Iterator<Item = &'a ParsedEntry> {
        self.iter().copied()
    }
}

pub mod change;
pub mod profile;
pub mod project;
pub mod subagent;
