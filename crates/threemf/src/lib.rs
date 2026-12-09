//! Reading 3MF (3D Manufacturing Format) packages for display purposes.
//!
//! ```no_run
//! let mut package = threemf::Package::open("model.3mf")?;
//! if let Some(png) = package.embedded_thumbnail() {
//!     // use the slicer's own preview
//! #   let _ = png;
//! }
//! let scene = package.load_scene()?;
//! println!("{} triangles", scene.triangles.len());
//! # Ok::<(), threemf::Error>(())
//! ```

#![forbid(unsafe_code)]

mod error;
mod limits;
mod model;
mod package;
mod paint;
mod scene;
mod slicer;
mod transform;

pub use error::{Error, Result};
pub use model::{DEFAULT_RGBA, Rgba};
pub use package::Package;
pub use scene::Scene;
pub use transform::Transform;

impl Package {
    /// Parses all build items into a single flattened [`Scene`].
    ///
    /// # Errors
    /// Fails on malformed models, exceeded safety limits, or when nothing is printable.
    pub fn load_scene(&mut self) -> Result<Scene> {
        scene::Loader::new(self).load()
    }
}
