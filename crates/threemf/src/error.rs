use std::io;

/// Everything that can go wrong while reading a 3MF package.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),

    #[error("not a valid ZIP/3MF container: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("invalid XML in {part}: {source}")]
    Xml {
        part: String,
        #[source]
        source: quick_xml::Error,
    },

    #[error("part {0} referenced but missing from the package")]
    MissingPart(String),

    #[error("malformed model in {part}: {msg}")]
    Malformed { part: String, msg: String },

    #[error("model exceeds the safety limit: {0}")]
    LimitExceeded(&'static str),

    #[error("package contains no printable geometry")]
    NoGeometry,
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
