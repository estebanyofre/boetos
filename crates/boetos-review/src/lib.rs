//! Pure diff preparation and validation for Boetos.

mod draft;
mod evaluation;
mod patch;
mod preparation;
mod validation;

pub use draft::{Draft, DraftChange, project_draft};
pub use evaluation::{
    CaseReport, EvalCounts, EvalReport, ExpectedCase, ExpectedLocation, ExpectedOmission,
};
pub use preparation::*;
pub use validation::*;
