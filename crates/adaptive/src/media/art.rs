use super::color::{self, Colors};
use async_channel::{Receiver, Sender, bounded};
use image::DynamicImage;
use std::io::Cursor;

pub struct Textures {
    pub cover: Vec<u8>,
    pub backdrop: Vec<u8>,
    pub colors: Option<Colors>,
}

pub struct Prepared {
    pub revision: u64,
    pub art: Option<Textures>,
}

pub struct Processor {
    pub revision: u64,
    jobs: Sender<(u64, DynamicImage)>,
}

impl Processor {
    pub fn new() -> (Self, Receiver<Prepared>) {
        // Keep only the most recent request and reply, even during fast skips.
        let (jobs, input) = bounded::<(u64, DynamicImage)>(1);
        let (output, ready) = bounded(1);
        std::thread::Builder::new()
            .name("Jarvis Artwork".into())
            .spawn(move || {
                while let Ok((revision, img)) = input.recv_blocking() {
                    let art = prepare(&img);
                    if output.force_send(Prepared { revision, art }).is_err() {
                        break;
                    }
                }
            })
            .expect("Jarvis Artwork worker");
        (Self { revision: 0, jobs }, ready)
    }

    pub fn request(&mut self, image: Option<DynamicImage>) {
        self.revision = self.revision.wrapping_add(1);
        if let Some(img) = image {
            let _ = self.jobs.force_send((self.revision, img));
        }
    }
}

fn encode(img: &DynamicImage) -> Option<Vec<u8>> {
    let mut bytes = Cursor::new(Vec::new());
    img.write_to(&mut bytes, image::ImageFormat::Png).ok()?;
    Some(bytes.into_inner())
}

fn prepare(img: &DynamicImage) -> Option<Textures> {
    if img.width() == 0 || img.height() == 0 {
        return None;
    }
    let rgba = img.thumbnail(180, 180).into_rgba8();
    let colors = color::extract(rgba.pixels().map(|p| p.0));
    let thumb = DynamicImage::ImageRgba8(rgba);
    // Downsample before blurring. The texture is reused at every frame.
    let wash = thumb
        .resize_exact(36, 28, image::imageops::FilterType::Triangle)
        .blur(5.5);
    Some(Textures {
        cover: encode(&thumb)?,
        backdrop: encode(&wash)?,
        colors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};
    fn sleeve(rgb: [u8; 4]) -> DynamicImage {
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(320, 320, Rgba(rgb)))
    }
    #[test]
    fn processed_art_contains_two_valid_textures() {
        let art = prepare(&sleeve([230, 0, 0, 255])).unwrap();
        assert_eq!(image::load_from_memory(&art.cover).unwrap().width(), 180);
        let bg = image::load_from_memory(&art.backdrop).unwrap();
        assert_eq!((bg.width(), bg.height()), (36, 28));
        let color = art.colors.unwrap().main;
        assert!(color >> 16 > color & 255);
        assert!(prepare(&DynamicImage::new_rgba8(0, 0)).is_none());
    }
    #[test]
    fn burst_of_track_changes_keeps_last_job() {
        let (mut worker, ready) = Processor::new();
        for _ in 0..5 {
            worker.request(Some(sleeve([230, 10, 10, 255])));
        }
        worker.request(Some(sleeve([0, 5, 220, 255])));
        let latest = worker.revision;
        drop(worker);
        let mut last = None;
        while let Ok(r) = ready.recv_blocking() {
            last = Some(r);
        }
        let reply = last.unwrap();
        assert_eq!(reply.revision, latest);
        let main = reply.art.unwrap().colors.unwrap().main;
        assert!(main & 255 > main >> 16);
    }
}
