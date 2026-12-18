use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;
use spes_geometry::Size;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct ImageData {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl ImageData {
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        assert!(width > 0 && height > 0, "image dimensions are positive");
        assert_eq!(
            pixels.len(),
            width as usize * height as usize * 4,
            "image pixels are RGBA8"
        );
        Self {
            width,
            height,
            pixels,
        }
    }

    pub fn from_encoded(bytes: &[u8]) -> Self {
        let decoded = image::load_from_memory(bytes).expect("the image bytes decode");
        let rgba = decoded.to_rgba8();
        Self {
            width: rgba.width(),
            height: rgba.height(),
            pixels: rgba.into_raw(),
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }
}

#[derive(Clone, Debug)]
pub enum ImageSource {
    Raster(ImageData),
    Vector(String),
}

impl ImageSource {
    pub fn from_encoded(bytes: &[u8]) -> Self {
        Self::Raster(ImageData::from_encoded(bytes))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageIntrinsic {
    pub id: u64,
    pub size: Size,
    pub vector: bool,
}

#[derive(Clone)]
pub(crate) struct ImageAsset {
    pub(crate) id: u64,
    pub(crate) source: ImageSource,
    pub(crate) size: Size,
    pub(crate) vector: bool,
}

#[derive(Clone, Default)]
pub struct ImageStore {
    assets: HashMap<String, ImageAsset>,
    next_id: u64,
}

impl ImageStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, name: impl Into<String>, source: ImageSource) {
        let name = name.into();
        assert!(!name.is_empty(), "an image name is not empty");
        let (size, vector) = match &source {
            ImageSource::Raster(data) => (Size::new(data.width as f32, data.height as f32), false),
            ImageSource::Vector(svg) => {
                let tree = parse_svg(svg);
                let size = tree.size();
                (Size::new(size.width(), size.height()), true)
            }
        };
        assert!(
            size.width > 0.0 && size.height > 0.0,
            "an image {name:?} has a positive intrinsic size"
        );
        self.next_id += 1;
        self.assets.insert(
            name,
            ImageAsset {
                id: self.next_id,
                source,
                size,
                vector,
            },
        );
    }

    pub fn remove(&mut self, name: &str) -> bool {
        self.assets.remove(name).is_some()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.assets.contains_key(name)
    }

    pub fn intrinsic(&self, name: &str) -> Option<ImageIntrinsic> {
        self.assets.get(name).map(|asset| ImageIntrinsic {
            id: asset.id,
            size: asset.size,
            vector: asset.vector,
        })
    }

    pub(crate) fn asset(&self, name: &str) -> Option<&ImageAsset> {
        self.assets.get(name)
    }
}

fn parse_svg(svg: &str) -> usvg::Tree {
    usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default())
        .expect("the vector image is valid SVG")
}

pub(crate) fn rasterize_svg(svg: &str, width: u32, height: u32) -> ImageData {
    let tree = parse_svg(svg);
    let mut pixmap = Pixmap::new(width, height).expect("the raster target has a valid size");
    let scale_x = width as f32 / tree.size().width();
    let scale_y = height as f32 / tree.size().height();
    resvg::render(
        &tree,
        Transform::from_scale(scale_x, scale_y),
        &mut pixmap.as_mut(),
    );
    ImageData::new(width, height, pixmap.take_demultiplied())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_registers_rasters_and_vectors() {
        let data = ImageData::new(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]);
        let mut store = ImageStore::new();
        store.insert("raster", ImageSource::Raster(data));
        let raster = store.intrinsic("raster").unwrap();
        assert_eq!(raster.size, Size::new(2.0, 1.0));
        assert!(!raster.vector);
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="20"><rect width="10" height="20" fill="#ff0000"/></svg>"##;
        store.insert("icon", ImageSource::Vector(svg.into()));
        let vector = store.intrinsic("icon").unwrap();
        assert_eq!(vector.size, Size::new(10.0, 20.0));
        assert!(vector.vector);
        let rendered = rasterize_svg(svg, 5, 10);
        assert_eq!((rendered.width(), rendered.height()), (5, 10));
        assert!(rendered.pixels()[0] > 200);
        assert!(store.remove("icon"));
        assert!(store.intrinsic("icon").is_none());
    }
}
