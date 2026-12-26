mod contracts;
mod errors;
mod support;

use std::{error::Error, fmt, io};

use cellblit::CellContent;

use super::*;
use crate::review::source::RepoPath;
use support::*;

#[derive(Debug)]
enum TestError {
    Io(io::Error),
    Render(ReviewRenderError),
}

impl fmt::Display for TestError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => error.fmt(formatter),
            Self::Render(error) => error.fmt(formatter),
        }
    }
}

impl Error for TestError {}

impl From<io::Error> for TestError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<ReviewRenderError> for TestError {
    fn from(error: ReviewRenderError) -> Self {
        Self::Render(error)
    }
}

type TestResult = Result<(), TestError>;
