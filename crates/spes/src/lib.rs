pub use spes_color as color;
pub use spes_data as data;
pub use spes_document as document;
pub use spes_geometry as geometry;
pub use spes_gpu as gpu;
pub use spes_image as image;
pub use spes_input as input;
pub use spes_layout as layout;
pub use spes_locale as locale;
pub use spes_paint as paint;
pub use spes_platform as platform;
pub use spes_render as render;
pub use spes_text as text;
pub use spes_transfer as transfer;
pub use spes_ui as ui;

#[cfg(test)]
mod tests {
    use crate::data::{Path, Value};
    use crate::geometry::{Point, Size};
    use crate::gpu::{Backend, GpuDevice};
    use crate::render::{Offscreen, Renderer};
    use crate::ui::{Ui, UiEvent};

    const DOCUMENT: &str = r##"
        [data]
        count = 2
        show_panel = true

        [ui]
        width = "100%"
        height = "100%"
        background = "#101820"

        [[ui.children]]
        name = "panel"
        visible = "{show_panel}"
        position = "absolute"
        left = 16
        top = 16
        width = 160
        height = 88
        radius = 12
        background = { from = "#ff5533", to = "#3311ff", direction = "vertical" }

        [[ui.children]]
        name = "label"
        position = "absolute"
        left = 28
        top = 34
        width = 140
        height = 40
        text = "{count} items"
        color = "#ffffff"
        font_size = 22
        pointer = true
        "##;

    #[test]
    fn data_driven_render_loop_updates_across_frames() {
        let viewport = Size::new(192.0, 120.0);
        for backend in Backend::ALL {
            let gpu = match GpuDevice::open_backend(backend)
                .or_else(|_| GpuDevice::open_software(backend))
            {
                Ok(gpu) => gpu,
                Err(_) => continue,
            };
            eprintln!(
                "end-to-end render on {:?} {}",
                gpu.backend(),
                gpu.info().name
            );
            let mut ui = Ui::from_toml(DOCUMENT, viewport);
            let label = ui.document().find("label").unwrap();
            assert_eq!(ui.resolved(label).unwrap().text.as_deref(), Some("2 items"));
            assert_eq!(ui.pointer_move(Point::new(40.0, 45.0)), Some(label));
            assert_eq!(ui.pointer_down(Point::new(40.0, 45.0)), Some(label));
            assert_eq!(
                ui.pointer_up(Point::new(40.0, 45.0)),
                Some(UiEvent::Click(label))
            );
            let target = Offscreen::new(gpu.device(), 192, 120);
            let mut renderer = Renderer::new(&gpu);
            let resource_handle = ui.resources();
            let resources = resource_handle
                .lock()
                .expect("ui resources are not borrowed recursively");
            renderer.render_with_images(
                &gpu,
                target.target(),
                viewport,
                1.0,
                crate::render::RenderFrame {
                    scene: ui.scene(),
                    atlas: resources.atlas(),
                    images: Some(resources.image_atlas()),
                    timing: crate::render::FrameTiming::default(),
                },
            );
            drop(resources);
            let first = target.read_rgba8(&gpu);
            let background = pixel(&first, 192, 180, 110);
            assert!(
                background[0] < 40 && background[2] > 15,
                "background {background:?}"
            );
            let gradient_top = pixel(&first, 192, 24, 20);
            let gradient_bottom = pixel(&first, 192, 24, 100);
            assert!(
                gradient_top[0] > gradient_bottom[0] + 80,
                "gradient {gradient_top:?} {gradient_bottom:?}"
            );
            let text_pixels = first
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|pixel| pixel[0] > 200 && pixel[1] > 200 && pixel[2] > 200)
                .count();
            assert!(text_pixels > 20, "text coverage {text_pixels}");
            let generation = ui.generation();
            ui.store_mut().set(&Path::parse("count"), Value::Int(100));
            ui.update();
            assert!(ui.generation() > generation);
            assert_eq!(
                ui.resolved(label).unwrap().text.as_deref(),
                Some("100 items")
            );
            let resource_handle = ui.resources();
            let resources = resource_handle
                .lock()
                .expect("ui resources are not borrowed recursively");
            renderer.render_with_images(
                &gpu,
                target.target(),
                viewport,
                1.0,
                crate::render::RenderFrame {
                    scene: ui.scene(),
                    atlas: resources.atlas(),
                    images: Some(resources.image_atlas()),
                    timing: crate::render::FrameTiming::default(),
                },
            );
            drop(resources);
            let second = target.read_rgba8(&gpu);
            assert_ne!(first, second, "the second frame reflects the new data");
            ui.store_mut()
                .set(&Path::parse("show_panel"), Value::Bool(false));
            ui.update();
            let resource_handle = ui.resources();
            let resources = resource_handle
                .lock()
                .expect("ui resources are not borrowed recursively");
            renderer.render_with_images(
                &gpu,
                target.target(),
                viewport,
                1.0,
                crate::render::RenderFrame {
                    scene: ui.scene(),
                    atlas: resources.atlas(),
                    images: Some(resources.image_atlas()),
                    timing: crate::render::FrameTiming::default(),
                },
            );
            drop(resources);
            let third = target.read_rgba8(&gpu);
            let hidden = pixel(&third, 192, 24, 20);
            assert!(hidden[0] < 40, "panel hidden {hidden:?}");
        }
    }

    fn pixel(pixels: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let offset = ((y * width + x) * 4) as usize;
        [
            pixels[offset],
            pixels[offset + 1],
            pixels[offset + 2],
            pixels[offset + 3],
        ]
    }
}
