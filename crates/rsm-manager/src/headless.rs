//! Pure-Rust off-screen software rasterizer for `egui::FullOutput` -> PNG.
//! Creates ZERO OS windows, requires ZERO GPU/OpenGL/Vulkan context, and renders pixel-exact
//! nearest-neighbor QR codes and embedded Archivo / Azeret Mono typography.

use std::collections::HashMap;
use std::path::Path;

use egui::epaint::{ImageData, Primitive, TextureId};
use egui::{Color32, Pos2, RawInput, Rect, TextureFilter, TexturesDelta, Vec2};
use image::{Rgba, RgbaImage};

use crate::state::all_screenshot_fixtures;
use crate::ui::RsmManagerApp;

struct SoftTexture {
    width: usize,
    height: usize,
    pixels: Vec<Color32>, // premultiplied sRGBA
    nearest: bool,
}

impl SoftTexture {
    fn from_image_data(data: &ImageData, nearest: bool) -> Self {
        let [w, h] = data.size();
        let pixels = match data {
            ImageData::Color(c) => c.pixels.clone(),
            ImageData::Font(f) => f.srgba_pixels(None).collect(),
        };
        Self {
            width: w,
            height: h,
            pixels,
            nearest,
        }
    }

    fn patch(&mut self, pos: [usize; 2], data: &ImageData) {
        let [pw, ph] = data.size();
        let src: Vec<Color32> = match data {
            ImageData::Color(c) => c.pixels.clone(),
            ImageData::Font(f) => f.srgba_pixels(None).collect(),
        };
        for y in 0..ph {
            let dy = pos[1] + y;
            if dy >= self.height {
                continue;
            }
            for x in 0..pw {
                let dx = pos[0] + x;
                if dx >= self.width {
                    continue;
                }
                self.pixels[dy * self.width + dx] = src[y * pw + x];
            }
        }
    }

    #[inline]
    fn sample(&self, u: f32, v: f32) -> Color32 {
        if self.width == 0 || self.height == 0 {
            return Color32::WHITE;
        }
        let u = u.clamp(0.0, 1.0);
        let v = v.clamp(0.0, 1.0);
        if self.nearest {
            let x = ((u * self.width as f32).floor() as usize).min(self.width - 1);
            let y = ((v * self.height as f32).floor() as usize).min(self.height - 1);
            self.pixels[y * self.width + x]
        } else {
            let fx = (u * self.width as f32 - 0.5).clamp(0.0, (self.width - 1) as f32);
            let fy = (v * self.height as f32 - 0.5).clamp(0.0, (self.height - 1) as f32);
            let x0 = fx.floor() as usize;
            let y0 = fy.floor() as usize;
            let x1 = (x0 + 1).min(self.width - 1);
            let y1 = (y0 + 1).min(self.height - 1);
            let tx = fx - x0 as f32;
            let ty = fy - y0 as f32;

            let c00 = self.pixels[y0 * self.width + x0];
            let c10 = self.pixels[y0 * self.width + x1];
            let c01 = self.pixels[y1 * self.width + x0];
            let c11 = self.pixels[y1 * self.width + x1];

            let bilerp = |a: u8, b: u8, c: u8, d: u8| -> u8 {
                let top = a as f32 * (1.0 - tx) + b as f32 * tx;
                let bot = c as f32 * (1.0 - tx) + d as f32 * tx;
                (top * (1.0 - ty) + bot * ty).round().clamp(0.0, 255.0) as u8
            };
            Color32::from_rgba_premultiplied(
                bilerp(c00.r(), c10.r(), c01.r(), c11.r()),
                bilerp(c00.g(), c10.g(), c01.g(), c11.g()),
                bilerp(c00.b(), c10.b(), c01.b(), c11.b()),
                bilerp(c00.a(), c10.a(), c01.a(), c11.a()),
            )
        }
    }
}

fn apply_textures_delta(textures: &mut HashMap<TextureId, SoftTexture>, delta: &TexturesDelta) {
    for (id, img_delta) in &delta.set {
        let nearest = img_delta.options.magnification == TextureFilter::Nearest;
        if let Some(pos) = img_delta.pos {
            if let Some(existing) = textures.get_mut(id) {
                existing.patch(pos, &img_delta.image);
            }
        } else {
            textures.insert(*id, SoftTexture::from_image_data(&img_delta.image, nearest));
        }
    }
    for id in &delta.free {
        textures.remove(id);
    }
}

#[inline]
fn edge_fn(a: Pos2, b: Pos2, c: Pos2) -> f32 {
    (c.x - a.x) * (b.y - a.y) - (c.y - a.y) * (b.x - a.x)
}

#[inline]
fn mul_u8(a: u8, b: u8) -> u8 {
    ((a as u16 * b as u16 + 127) / 255) as u8
}

#[inline]
fn blend_premul(dst: &mut [u8; 4], src: Color32) {
    let sa = src.a();
    if sa == 0 {
        return;
    }
    if sa == 255 {
        dst[0] = src.r();
        dst[1] = src.g();
        dst[2] = src.b();
        dst[3] = 255;
        return;
    }
    let inv_a = 255 - sa;
    dst[0] = src.r().saturating_add(mul_u8(dst[0], inv_a));
    dst[1] = src.g().saturating_add(mul_u8(dst[1], inv_a));
    dst[2] = src.b().saturating_add(mul_u8(dst[2], inv_a));
    dst[3] = sa.saturating_add(mul_u8(dst[3], inv_a));
}

/// Render a single `RsmManagerApp` state off-screen into an RGBA image at `width x height`.
pub fn render_app_to_image(app: &mut RsmManagerApp, width: u32, height: u32) -> RgbaImage {
    let ctx = egui::Context::default();
    crate::theme::install_fonts_and_style(&ctx);
    let mut textures: HashMap<TextureId, SoftTexture> = HashMap::new();

    let raw_input = || RawInput {
        screen_rect: Some(Rect::from_min_size(
            Pos2::ZERO,
            Vec2::new(width as f32, height as f32),
        )),
        ..Default::default()
    };

    // Pass 1: warm up fonts, textures, and layout measurements
    let out1 = ctx.run(raw_input(), |ctx| app.render_ui(ctx));
    apply_textures_delta(&mut textures, &out1.textures_delta);

    // Pass 2: settled layout render
    let out2 = ctx.run(raw_input(), |ctx| app.render_ui(ctx));
    apply_textures_delta(&mut textures, &out2.textures_delta);

    let primitives = ctx.tessellate(out2.shapes, 1.0);

    let mut fb = vec![[0x0cu8, 0x0du8, 0x10u8, 0xffu8]; (width * height) as usize];

    for cp in primitives {
        let Primitive::Mesh(mesh) = cp.primitive else {
            continue;
        };
        let clip_min_x = (cp.clip_rect.min.x.floor() as i32).clamp(0, width as i32);
        let clip_min_y = (cp.clip_rect.min.y.floor() as i32).clamp(0, height as i32);
        let clip_max_x = (cp.clip_rect.max.x.ceil() as i32).clamp(0, width as i32);
        let clip_max_y = (cp.clip_rect.max.y.ceil() as i32).clamp(0, height as i32);
        if clip_min_x >= clip_max_x || clip_min_y >= clip_max_y {
            continue;
        }

        let tex = textures.get(&mesh.texture_id);

        for tri in mesh.indices.chunks_exact(3) {
            let v0 = mesh.vertices[tri[0] as usize];
            let v1 = mesh.vertices[tri[1] as usize];
            let v2 = mesh.vertices[tri[2] as usize];

            let area = edge_fn(v0.pos, v1.pos, v2.pos);
            if area.abs() < 1e-6 {
                continue;
            }
            let sign = if area > 0.0 { 1.0 } else { -1.0 };
            let inv_area = 1.0 / area;

            let min_x = (v0.pos.x.min(v1.pos.x).min(v2.pos.x).floor() as i32).max(clip_min_x);
            let max_x = (v0.pos.x.max(v1.pos.x).max(v2.pos.x).ceil() as i32).min(clip_max_x);
            let min_y = (v0.pos.y.min(v1.pos.y).min(v2.pos.y).floor() as i32).max(clip_min_y);
            let max_y = (v0.pos.y.max(v1.pos.y).max(v2.pos.y).ceil() as i32).min(clip_max_y);

            let uniform_color = v0.color == v1.color && v1.color == v2.color;

            for y in min_y..max_y {
                let py = y as f32 + 0.5;
                let row_off = (y as u32 * width) as usize;
                for x in min_x..max_x {
                    let px = x as f32 + 0.5;
                    let p = Pos2::new(px, py);

                    let w0 = edge_fn(v1.pos, v2.pos, p) * sign;
                    let w1 = edge_fn(v2.pos, v0.pos, p) * sign;
                    let w2 = edge_fn(v0.pos, v1.pos, p) * sign;
                    if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                        continue;
                    }

                    let b0 = (w0 * sign) * inv_area;
                    let b1 = (w1 * sign) * inv_area;
                    let b2 = (w2 * sign) * inv_area;

                    let vc = if uniform_color {
                        v0.color
                    } else {
                        Color32::from_rgba_premultiplied(
                            (v0.color.r() as f32 * b0
                                + v1.color.r() as f32 * b1
                                + v2.color.r() as f32 * b2)
                                .round() as u8,
                            (v0.color.g() as f32 * b0
                                + v1.color.g() as f32 * b1
                                + v2.color.g() as f32 * b2)
                                .round() as u8,
                            (v0.color.b() as f32 * b0
                                + v1.color.b() as f32 * b1
                                + v2.color.b() as f32 * b2)
                                .round() as u8,
                            (v0.color.a() as f32 * b0
                                + v1.color.a() as f32 * b1
                                + v2.color.a() as f32 * b2)
                                .round() as u8,
                        )
                    };

                    let src = if let Some(t) = tex {
                        let u = v0.uv.x * b0 + v1.uv.x * b1 + v2.uv.x * b2;
                        let v = v0.uv.y * b0 + v1.uv.y * b1 + v2.uv.y * b2;
                        let tc = t.sample(u, v);
                        Color32::from_rgba_premultiplied(
                            mul_u8(vc.r(), tc.r()),
                            mul_u8(vc.g(), tc.g()),
                            mul_u8(vc.b(), tc.b()),
                            mul_u8(vc.a(), tc.a()),
                        )
                    } else {
                        vc
                    };

                    blend_premul(&mut fb[row_off + x as usize], src);
                }
            }
        }
    }

    let mut img = RgbaImage::new(width, height);
    for (i, px) in fb.into_iter().enumerate() {
        let x = (i as u32) % width;
        let y = (i as u32) / width;
        img.put_pixel(x, y, Rgba(px));
    }
    img
}

/// Render all UI states headlessly to PNGs at `1200x760` (plus compact `1180x680` & `1024x640`
/// viewport checks for Action Preview & Main Stage List) inside `out_dir`.
pub fn render_all_states_to_dir(out_dir: &Path) -> Result<Vec<std::path::PathBuf>, Box<dyn std::error::Error>> {
    std::fs::create_dir_all(out_dir)?;
    let mut written = Vec::new();
    for (name, state) in all_screenshot_fixtures() {
        let mut app = RsmManagerApp::new_headless(state.clone());
        let img = render_app_to_image(&mut app, 1200, 760);
        let path = out_dir.join(format!("{name}.png"));
        img.save(&path)?;
        written.push(path);

        if name == "07_action_preview" {
            for (cw, ch) in [(1180, 680), (1024, 640)] {
                let mut compact_app = RsmManagerApp::new_headless(state.clone());
                let cimg = render_app_to_image(&mut compact_app, cw, ch);
                let cpath = out_dir.join(format!("{name}_{cw}x{ch}.png"));
                cimg.save(&cpath)?;
                written.push(cpath);
            }
        } else if name == "21_layout_long_title" {
            // Responsive layout proof widths (narrow -> full HD) + one short-height check for the rail.
            for (cw, ch) in [(900, 800), (1185, 800), (1600, 800), (1920, 800), (1185, 600), (860, 580)] {
                let mut sized_app = RsmManagerApp::new_headless(state.clone());
                let simg = render_app_to_image(&mut sized_app, cw, ch);
                let spath = out_dir.join(format!("{name}_{cw}x{ch}.png"));
                simg.save(&spath)?;
                written.push(spath);
            }
        } else if name == "19_v3_security_and_foreign" {
            let mut compact_app = RsmManagerApp::new_headless(state);
            let cimg = render_app_to_image(&mut compact_app, 1180, 680);
            let cpath = out_dir.join(format!("{name}_1180x680.png"));
            cimg.save(&cpath)?;
            written.push(cpath);
        }
    }
    Ok(written)
}
