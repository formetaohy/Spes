use super::{Ui, UiResources};
use spes_document::CursorStyle;
use spes_geometry::Point;
use spes_image::ImageData;

#[derive(Clone, Debug, PartialEq)]
pub struct CursorImage {
    name: String,
    data: ImageData,
    hotspot_x: u16,
    hotspot_y: u16,
    image_revision: u64,
}

impl CursorImage {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn data(&self) -> &ImageData {
        &self.data
    }

    pub fn hotspot_x(&self) -> u16 {
        self.hotspot_x
    }

    pub fn hotspot_y(&self) -> u16 {
        self.hotspot_y
    }

    pub fn image_revision(&self) -> u64 {
        self.image_revision
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CursorRequest {
    icon: CursorStyle,
    image: Option<CursorImage>,
}

impl CursorRequest {
    fn icon(icon: CursorStyle) -> Self {
        Self { icon, image: None }
    }

    pub fn icon_style(&self) -> CursorStyle {
        self.icon
    }

    pub fn image(&self) -> Option<&CursorImage> {
        self.image.as_ref()
    }
}

impl Ui {
    pub fn cursor_request_at(&mut self, point: Point) -> CursorRequest {
        self.with_resources(|ui, resources| {
            ui.update_with(resources);
            ui.resolve_cursor_request(resources, point)
        })
    }

    fn resolve_cursor_request(
        &mut self,
        resources: &mut UiResources,
        point: Point,
    ) -> CursorRequest {
        if self.reorder.as_ref().is_some_and(|state| state.active) {
            return CursorRequest::icon(CursorStyle::Grabbing);
        }
        if self.scrollbar_hit(point).is_some() {
            return CursorRequest::icon(CursorStyle::Default);
        }
        let Some(hit) = self.hit_node_any(point) else {
            return CursorRequest::icon(CursorStyle::Default);
        };
        let mut current = Some(hit);
        while let Some(candidate) = current {
            let node = self.document.node(candidate);
            let resolved = self
                .resolved
                .get(&candidate)
                .unwrap_or_else(|| panic!("cursor hit node {candidate:?} is resolved"));
            let fallback = if resolved.style.cursor != CursorStyle::Auto {
                Some(resolved.style.cursor)
            } else if self.is_editable(candidate) {
                Some(CursorStyle::Text)
            } else if node.role().is_link() && resolved.href.is_some() {
                Some(CursorStyle::Pointer)
            } else {
                None
            };
            if let Some(name) = &resolved.style.cursor_image {
                let revision = resources.image_revision;
                if let Some(data) = load_cursor_image(resources, name) {
                    let hotspot = resolved.style.cursor_hotspot;
                    assert!(
                        u32::from(hotspot.x) < data.width() && u32::from(hotspot.y) < data.height(),
                        "cursor hotspot ({}, {}) lies inside the {}x{} cursor image {name:?}",
                        hotspot.x,
                        hotspot.y,
                        data.width(),
                        data.height()
                    );
                    return CursorRequest {
                        icon: fallback.unwrap_or(CursorStyle::Default),
                        image: Some(CursorImage {
                            name: name.clone(),
                            data,
                            hotspot_x: hotspot.x,
                            hotspot_y: hotspot.y,
                            image_revision: revision,
                        }),
                    };
                }
            }
            if let Some(icon) = fallback {
                return CursorRequest::icon(icon);
            }
            current = node.parent();
        }
        CursorRequest::icon(CursorStyle::Default)
    }
}

fn load_cursor_image(resources: &mut UiResources, name: &str) -> Option<ImageData> {
    let intrinsic = resources.images.intrinsic(name)?;
    assert!(
        !intrinsic.vector,
        "cursor image {name:?} is a raster image resource"
    );
    resources.images.image_data(name)
}
