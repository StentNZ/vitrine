//! Safety limits. Thumbnailers run on untrusted files (anything a user downloads),
//! so every unbounded quantity in the format gets a hard cap.

/// Maximum size of the .3mf file itself (it is read into memory).
pub const MAX_PACKAGE_BYTES: u64 = 2 << 30;
/// Maximum uncompressed size of a single model part (guards against ZIP bombs).
pub const MAX_MODEL_PART_BYTES: u64 = 4 << 30;
/// Maximum size of an embedded preview image.
pub const MAX_THUMBNAIL_BYTES: u64 = 32 << 20;
/// Maximum size of a relationships part.
pub const MAX_RELS_BYTES: u64 = 1 << 20;
/// Maximum vertices and triangles parsed across all parts.
pub const MAX_PARSED_ELEMENTS: usize = 40_000_000;
/// Maximum triangles in the final scene after expanding component instances.
pub const MAX_SCENE_TRIANGLES: usize = 40_000_000;
/// Maximum nesting of `<components>` references.
pub const MAX_COMPONENT_DEPTH: usize = 32;
