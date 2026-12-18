use std::collections::HashMap;
use wgpu::{
    Device, Extent3d, Texture, TextureDescriptor, TextureDimension, TextureFormat, TextureUsages,
    TextureView, TextureViewDescriptor,
};

pub const LAYER_FORMAT: TextureFormat = TextureFormat::Rgba8UnormSrgb;
const RETAINED_PER_SIZE: usize = 8;

pub struct PooledTexture {
    size: (u32, u32),
    _texture: Texture,
    view: TextureView,
    in_use: bool,
}

impl PooledTexture {
    pub fn view(&self) -> &TextureView {
        &self.view
    }

    pub fn texture(&self) -> &Texture {
        &self._texture
    }
}

#[derive(Default)]
pub struct TexturePool {
    free: HashMap<(u32, u32), Vec<PooledTexture>>,
}

impl TexturePool {
    pub fn acquire(&mut self, device: &Device, width: u32, height: u32) -> PooledTexture {
        assert!(
            width > 0 && height > 0,
            "a layer texture has a non-zero area"
        );
        if let Some(list) = self.free.get_mut(&(width, height))
            && let Some(mut texture) = list.pop()
        {
            texture.in_use = true;
            return texture;
        }
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("spes.layer"),
            size: Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: LAYER_FORMAT,
            usage: TextureUsages::RENDER_ATTACHMENT
                | TextureUsages::TEXTURE_BINDING
                | TextureUsages::COPY_SRC
                | TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&TextureViewDescriptor::default());
        PooledTexture {
            size: (width, height),
            _texture: texture,
            view,
            in_use: true,
        }
    }

    pub fn release(&mut self, mut texture: PooledTexture) {
        assert!(texture.in_use, "a pooled texture is released once");
        texture.in_use = false;
        self.free.entry(texture.size).or_default().push(texture);
    }

    pub fn end_frame(&mut self) {
        for list in self.free.values_mut() {
            list.truncate(RETAINED_PER_SIZE);
        }
    }
}
