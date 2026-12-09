//! Flattens the build items of a package into one triangle soup in world space.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;

use crate::error::{Error, Result};
use crate::limits;
use crate::model::{self, DEFAULT_RGBA, Mesh, ModelPart, Object, ParseBudget, Rgba};
use crate::package::Package;
use crate::slicer::SlicerInfo;
use crate::transform::Transform;

/// Everything to be drawn, in millimetres, Z up (3MF convention).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scene {
    pub positions: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// One colour per triangle.
    pub colors: Vec<Rgba>,
}

impl Scene {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    /// Axis-aligned bounds `(min, max)` of the vertices actually used by triangles.
    #[must_use]
    pub fn bounds(&self) -> Option<([f32; 3], [f32; 3])> {
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for p in &self.positions {
            for i in 0..3 {
                min[i] = min[i].min(p[i]);
                max[i] = max[i].max(p[i]);
            }
        }
        (!self.is_empty()).then_some((min, max))
    }

    /// Appends `mesh` transformed by `xf`; `fallback(i)` colours triangle `i`
    /// when the file gives it no 3MF material.
    fn append_mesh(
        &mut self,
        mesh: &Mesh,
        xf: &Transform,
        fallback: impl Fn(usize) -> Option<Rgba>,
    ) -> Result<()> {
        if self.triangles.len() + mesh.triangles.len() > limits::MAX_SCENE_TRIANGLES {
            return Err(Error::LimitExceeded(
                "too many triangles after expanding instances",
            ));
        }
        let base = u32::try_from(self.positions.len())
            .map_err(|_| Error::LimitExceeded("vertex index overflow"))?;
        let mirrored = determinant(xf) < 0.0;

        self.positions
            .extend(mesh.vertices.iter().map(|&v| xf.apply(v)));
        self.triangles
            .extend(mesh.triangles.iter().map(|&[a, b, c]| {
                // Keep outward-facing winding under mirroring transforms.
                if mirrored {
                    [base + a, base + c, base + b]
                } else {
                    [base + a, base + b, base + c]
                }
            }));
        self.colors.extend(
            mesh.colors
                .iter()
                .enumerate()
                .map(|(i, c)| c.or_else(|| fallback(i)).unwrap_or(DEFAULT_RGBA)),
        );
        Ok(())
    }
}

fn parse_part(package: &mut Package, name: &str, budget: &ParseBudget) -> Result<ModelPart> {
    let reader = package.open_part(name, limits::MAX_MODEL_PART_BYTES)?;
    model::parse_model(reader, name, budget)
}

fn determinant(xf: &Transform) -> f32 {
    let m = &xf.0;
    m[0] * (m[4] * m[8] - m[5] * m[7]) - m[1] * (m[3] * m[8] - m[5] * m[6])
        + m[2] * (m[3] * m[7] - m[4] * m[6])
}

pub(crate) struct Loader<'a> {
    package: &'a mut Package,
    parts: HashMap<String, Arc<ModelPart>>,
    budget: ParseBudget,
    slicer: SlicerInfo,
    scene: Scene,
}

impl<'a> Loader<'a> {
    pub(crate) fn new(package: &'a mut Package) -> Self {
        Self {
            package,
            parts: HashMap::new(),
            budget: ParseBudget::default(),
            slicer: SlicerInfo::default(),
            scene: Scene::default(),
        }
    }

    pub(crate) fn load(mut self) -> Result<Scene> {
        let root_name = self.package.root_model_part()?;
        let root = self.part(&root_name)?;
        self.prefetch_parts(&root, &root_name);
        self.slicer = SlicerInfo::load(self.package);
        let to_mm = Transform::uniform_scale(root.unit_scale);

        for item in &root.build {
            let part = item.path.as_deref().unwrap_or(&root_name);
            let xf = item.transform.then(&to_mm);
            if let Err(e) = self.instantiate(part, item.object_id, item.object_id, &xf, 0) {
                // A broken item should not hide the rest of the plate, but limit errors must abort.
                if matches!(e, Error::LimitExceeded(_)) {
                    return Err(e);
                }
                log::warn!("skipping build item {}: {e}", item.object_id);
            }
        }

        if self.scene.is_empty() {
            return Err(Error::NoGeometry);
        }
        Ok(self.scene)
    }

    /// Parses the external parts referenced from the root part concurrently.
    ///
    /// Slicers (Bambu Studio, `OrcaSlicer`) store every object in its own part, and
    /// inflating plus parsing them dominates load time. Failures are ignored here;
    /// `instantiate` parses the part again and reports the error in context.
    fn prefetch_parts(&mut self, root: &ModelPart, root_name: &str) {
        let mut pending: Vec<String> = root
            .objects
            .values()
            .filter_map(|o| match o {
                Object::Components(c) => Some(c.iter().filter_map(|c| c.path.clone())),
                Object::Mesh(_) => None,
            })
            .flatten()
            .chain(root.build.iter().filter_map(|i| i.path.clone()))
            .filter(|p| p != root_name && !self.parts.contains_key(p))
            .collect();
        pending.sort_unstable();
        pending.dedup();
        if pending.len() < 2 {
            return; // nothing to gain over the serial path
        }

        let threads = thread::available_parallelism()
            .map_or(1, usize::from)
            .min(pending.len());
        let queue = Mutex::new(pending);
        let budget = &self.budget;
        let parsed: Vec<(String, ModelPart)> = thread::scope(|scope| {
            let workers: Vec<_> = (0..threads)
                .map(|_| {
                    let mut package = self.package.clone();
                    let queue = &queue;
                    scope.spawn(move || {
                        let mut done = Vec::new();
                        while let Some(name) = queue.lock().ok().and_then(|mut q| q.pop()) {
                            match parse_part(&mut package, &name, budget) {
                                Ok(part) => done.push((name, part)),
                                Err(e) => log::debug!("prefetch of {name} failed: {e}"),
                            }
                        }
                        done
                    })
                })
                .collect();
            workers
                .into_iter()
                .filter_map(|w| w.join().ok())
                .flatten()
                .collect()
        });
        for (name, part) in parsed {
            self.parts.insert(name, Arc::new(part));
        }
    }

    fn part(&mut self, name: &str) -> Result<Arc<ModelPart>> {
        if let Some(part) = self.parts.get(name) {
            return Ok(Arc::clone(part));
        }
        let part = Arc::new(parse_part(self.package, name, &self.budget)?);
        self.parts.insert(name.to_owned(), Arc::clone(&part));
        Ok(part)
    }

    /// `root_object` is the build item's object, which slicer metadata is keyed by.
    fn instantiate(
        &mut self,
        part_name: &str,
        root_object: u32,
        id: u32,
        xf: &Transform,
        depth: usize,
    ) -> Result<()> {
        if depth > limits::MAX_COMPONENT_DEPTH {
            return Err(Error::LimitExceeded("component nesting too deep (cycle?)"));
        }
        let part = self.part(part_name)?;
        let object = part.objects.get(&id).ok_or_else(|| Error::Malformed {
            part: part_name.to_owned(),
            msg: format!("reference to unknown object {id}"),
        })?;
        match object {
            Object::Mesh(mesh) => {
                if self.slicer.is_hidden(id) {
                    return Ok(()); // modifier / negative volume, not printed
                }
                let slicer = &self.slicer;
                self.scene.append_mesh(mesh, xf, |i| {
                    slicer.color(root_object, id, mesh.paint.get(i).copied().unwrap_or(0))
                })
            }
            Object::Components(components) => {
                for c in components {
                    let child_part = c.path.as_deref().unwrap_or(part_name);
                    let child_xf = c.transform.then(xf);
                    self.instantiate(child_part, root_object, c.object_id, &child_xf, depth + 1)?;
                }
                Ok(())
            }
        }
    }
}
