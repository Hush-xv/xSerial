//! Isolated D3D11 passes. Record on a private deferred context and restore
//! GPUI state on execution. No CPU map, staging readback or explicit flush.
use anyhow::{Context, Result};
use gpui_kit::{RenderImage, Window};
use std::{sync::Arc, time::Instant};
const HUE_SLOT: usize = 12 + prism_core::field::MAX_SOURCES;
type Frame = [[f32; 4]; HUE_SLOT + 1];
use windows::Win32::Graphics::{
    Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
    Direct3D11::*,
    Dxgi::Common::{
        DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_SAMPLE_DESC,
    },
};

#[derive(Default)]
pub(super) struct Ripple {
    pipeline: Option<Pipeline>,
    pub image: Option<Arc<RenderImage>>,
    sources: prism_core::field::Sources,
    failed: bool,
}

impl Ripple {
    pub fn press(&mut self, x: f32, y: f32) {
        self.sources.press(x, y);
    }
    pub fn clear(&mut self, w: &mut Window) {
        if let Some(tex) = self.image.take() {
            let _ = w.drop_image(tex);
        }
        *self = Self::default();
    }
    pub fn update(
        &mut self,
        w: &mut Window,
        now: Instant,
        extent: [f32; 2],
        dpi: f32,
        launch: bool,
        pointer: Option<(f32, f32)>,
        age: f32,
        time: f32,
        alpha: f32,
        intensity: f32,
        nebula_lift: f32,
        colors: [u32; 5],
        tone: usize,
        dark: bool,
        bank: usize,
        running: bool,
    ) -> bool {
        if self.failed {
            return false;
        }
        let [width, height] = extent;
        let dims = [
            (width * dpi).round().clamp(2., 2560.) as u32,
            (height * dpi).round().clamp(2., 1600.) as u32,
            (width / 7.).ceil().clamp(3., 380.) as u32,
            (height / 15.).ceil().clamp(3., 140.) as u32,
        ];
        if self
            .pipeline
            .as_ref()
            .is_some_and(|p| p.dims != dims || p.dpi != dpi)
        {
            self.clear(w);
        }
        let out = self.image.get_or_insert_with(|| {
            Arc::new(RenderImage::new(vec![image::Frame::new(
                image::RgbaImage::new(dims[0], dims[1]),
            )]))
        });
        let (x, y) = pointer.unwrap_or((-1000., -1000.));
        if launch {
            self.sources.launch(width * 0.5, height * 0.62);
        }
        let steps = self.sources.steps(now, running);
        let mut params = [[0f32; 4]; HUE_SLOT + 1];
        params[0] = [width, height, dims[0] as f32, dims[1] as f32];
        params[1] = [x, y, age, time];
        params[2] = [alpha, self.sources.decay, self.sources.burst, tone as f32];
        params[3] = [dims[2] as f32, dims[3] as f32, bank as f32, 0.];
        for (slot, rgb) in params[4..9].iter_mut().zip(colors) {
            *slot = [
                (rgb >> 16) as f32 / 255.,
                ((rgb >> 8) & 255) as f32 / 255.,
                (rgb & 255) as f32 / 255.,
                1.,
            ];
        }
        params[4][3] = intensity;
        params[5][3] = nebula_lift;
        let (lobes, hues) = prism_core::field::nebula(time, width, height, !running);
        params[9..12].copy_from_slice(&lobes);
        params[HUE_SLOT][..3].copy_from_slice(&hues);
        params[HUE_SLOT][3] = if dark { 0. } else { 1. };
        let result = w.update_device_image(out, &mut |device| {
            let device = device
                .downcast_ref::<ID3D11Device>()
                .context("D3D11 unavailable")?;
            if self.pipeline.as_ref().is_none_or(|p| p.device != *device) {
                self.pipeline = Some(Pipeline::new(device, dims, dpi)?);
            }
            let pipe = self.pipeline.as_mut().context("missing ripple pipeline")?;
            pipe.draw(params, steps, &mut self.sources)?;
            Ok(Box::new(pipe.output.texture.clone()))
        });
        if let Err(e) = result {
            eprintln!("Prism GPU ripple unavailable, using CPU: {e}");
            self.clear(w);
            self.failed = true;
            return false;
        }

        true
    }
}

struct Surface {
    texture: ID3D11Texture2D,
    target: ID3D11RenderTargetView,
    view: ID3D11ShaderResourceView,
}
impl Surface {
    fn new(device: &ID3D11Device, width: u32, height: u32, format: DXGI_FORMAT) -> Result<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let (mut tex, mut target, mut view) = (None, None, None);
        // One mip, one slice, default typed views. Dimensions are bounded by update().
        unsafe {
            device.CreateTexture2D(&desc, None, Some(&mut tex))?;
            let texture = tex.context("ripple texture")?;
            device.CreateRenderTargetView(&texture, None, Some(&mut target))?;
            device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
            Ok(Self {
                texture,
                target: target.context("ripple target")?,
                view: view.context("ripple view")?,
            })
        }
    }
}

struct Pipeline {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    params: ID3D11Buffer,
    font: ID3D11Buffer,
    vertex: ID3D11VertexShader,
    advance: ID3D11PixelShader,
    rest_shader: ID3D11PixelShader,
    rest_query: ID3D11Query,
    rest_pending: Option<u32>,
    glyph: ID3D11PixelShader,
    state: [Surface; 2],
    output: Surface,
    index: usize,
    dims: [u32; 4],
    dpi: f32,
    last_params: Option<Frame>,
}
impl Pipeline {
    fn new(device: &ID3D11Device, dims: [u32; 4], dpi: f32) -> Result<Self> {
        let (mut dc, mut params, mut vertex, mut advance, mut glyph) =
            (None, None, None, None, None);
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<Frame>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let mut font = None;
        let (mut rest_shader, mut rest_query) = (None, None);
        // Build resources only from embedded shader bytecode, on the atlas device.
        unsafe {
            device.CreateDeferredContext(0, Some(&mut dc))?;
            device.CreateBuffer(&desc, None, Some(&mut params))?;
            let rows = super::glyph_rows(dpi);
            let font_desc = D3D11_BUFFER_DESC {
                ByteWidth: std::mem::size_of_val(rows) as u32,
                Usage: D3D11_USAGE_IMMUTABLE,
                ..desc
            };
            let data = D3D11_SUBRESOURCE_DATA {
                pSysMem: rows.as_ptr().cast(),
                ..Default::default()
            };
            device.CreateBuffer(&font_desc, Some(&data), Some(&mut font))?;
            device.CreateQuery(
                &D3D11_QUERY_DESC {
                    Query: D3D11_QUERY_OCCLUSION,
                    MiscFlags: 0,
                },
                Some(&mut rest_query),
            )?;
            device.CreatePixelShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/aboveRest.cso")),
                None,
                Some(&mut rest_shader),
            )?;
            device.CreateVertexShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/vertex.cso")),
                None,
                Some(&mut vertex),
            )?;
            device.CreatePixelShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/advance.cso")),
                None,
                Some(&mut advance),
            )?;
            device.CreatePixelShader(
                include_bytes!(concat!(env!("OUT_DIR"), "/glyph.cso")),
                None,
                Some(&mut glyph),
            )?;
        }
        let grid = || Surface::new(device, dims[2], dims[3], DXGI_FORMAT_R32G32B32A32_FLOAT);
        let p = Self {
            device: device.clone(),
            context: dc.context("deferred context")?,
            font: font.context("glyph coverage")?,
            params: params.context("uniforms")?,
            vertex: vertex.context("vertex")?,
            rest_shader: rest_shader.context("wave threshold")?,
            rest_query: rest_query.context("wave query")?,
            rest_pending: None,
            advance: advance.context("advance")?,
            glyph: glyph.context("glyph")?,
            state: [grid()?, grid()?],
            output: Surface::new(device, dims[0], dims[1], DXGI_FORMAT_B8G8R8A8_UNORM)?,
            index: 0,
            dpi,
            dims,
            last_params: None,
        };
        // The first pass always reads grid zero and fully overwrites grid one.
        unsafe {
            p.context
                .ClearRenderTargetView(&p.state[0].target, &[0.; 4]);
        }
        Ok(p)
    }
    fn draw(
        &mut self,
        mut params: Frame,
        steps: usize,
        sources: &mut prism_core::field::Sources,
    ) -> Result<()> {
        // Bit-exact idle skip: when no simulation step runs, no occlusion query is
        // pending, and every uniform float matches the previous frame, the output
        // texture already holds the identical image.
        if steps == 0
            && self.rest_pending.is_none()
            && self
                .last_params
                .is_some_and(|prev| prev.iter().flatten().zip(params.iter().flatten()).all(|(a, b)| a.to_bits() == b.to_bits()))
        {
            return Ok(());
        }
        let c = &self.context;
        let vp = |i: usize| D3D11_VIEWPORT {
            Width: self.dims[i] as f32,
            Height: self.dims[i + 1] as f32,
            MaxDepth: 1.,
            ..Default::default()
        };
        // Frame, palette, lobes and sources match the registers in ripple.hlsl.
        // Unbind each input before reusing it as the next pass's render target.
        unsafe {
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.vertex, None);
            c.PSSetConstantBuffers(
                0,
                Some(&[Some(self.params.clone()), Some(self.font.clone())]),
            );
            c.UpdateSubresource(&self.params, 0, None, params.as_ptr().cast(), 0, 0);
            c.PSSetShader(&self.advance, None);
            c.RSSetViewports(Some(&[vp(2)]));
            if let Some(generation) = self.rest_pending {
                use windows::core::Interface;
                let dc = self.device.GetImmediateContext()?;
                let mut count = 0u64;
                // Preserve S_FALSE, which GetData's Result<()> wrapper discards.
                // Never flush or wait for a query during a paint callback.
                let status = (dc.vtable().GetData)(
                    dc.as_raw(),
                    self.rest_query.as_raw(),
                    (&mut count as *mut u64).cast(),
                    8,
                    D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
                );
                status.ok()?;
                if status.0 == 0 {
                    self.rest_pending = None;
                    if generation == sources.generation() && count == 0 && sources.undriven() {
                        sources.rest();
                    }
                }
            }
            let steps = if sources.settled() {
                steps.min(1)
            } else {
                steps
            };
            for step in 0..steps {
                params[3][3] = if sources.settled() {
                    -1.
                } else if step + 1 == steps {
                    1.
                } else {
                    0.
                };
                if !sources.settled() {
                    params[12..HUE_SLOT].copy_from_slice(&sources.tick());
                }
                c.UpdateSubresource(&self.params, 0, None, params.as_ptr().cast(), 0, 0);
                let next = 1 - self.index;
                c.OMSetRenderTargets(Some(&[Some(self.state[next].target.clone())]), None);
                c.PSSetShaderResources(0, Some(&[Some(self.state[self.index].view.clone())]));
                c.Draw(3, 0);
                c.PSSetShaderResources(0, Some(&[None]));
                self.index = next;
            }
            if steps > 0 && sources.undriven() && self.rest_pending.is_none() {
                c.OMSetRenderTargets(
                    Some(&[Some(self.state[1 - self.index].target.clone())]),
                    None,
                );
                c.PSSetShaderResources(0, Some(&[Some(self.state[self.index].view.clone())]));
                c.PSSetShader(&self.rest_shader, None);
                c.Begin(&self.rest_query);
                c.Draw(3, 0);
                c.End(&self.rest_query);
                self.rest_pending = Some(sources.generation());
                c.PSSetShaderResources(0, Some(&[None]));
            }
            c.OMSetRenderTargets(Some(&[Some(self.output.target.clone())]), None);
            c.PSSetShaderResources(0, Some(&[Some(self.state[self.index].view.clone())]));
            c.PSSetShader(&self.glyph, None);
            c.RSSetViewports(Some(&[vp(0)]));
            c.Draw(3, 0);
            let mut list = None;
            c.FinishCommandList(false, Some(&mut list))?;
            self.device
                .GetImmediateContext()?
                .ExecuteCommandList(&list.context("ripple commands")?, true);
        }
        self.last_params = Some(params);
        Ok(())
    }
}
