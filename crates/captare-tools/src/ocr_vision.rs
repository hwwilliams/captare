//! Text recognition with Apple Vision (`VNRecognizeTextRequest`), built into macOS: nothing
//! to install. Other systems: [`available`] is false.

use anyhow::Result;
use image::RgbaImage;

/// Whether Vision can read here.
pub fn available() -> bool {
    cfg!(target_os = "macos")
}

/// The codes of the languages it reads ("en-US", "de-DE", …).
pub fn languages() -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        imp::languages().unwrap_or_else(|e| {
            log::warn!("macOS doesn't tell its text recognition languages: {e:#}");
            Vec::new()
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

/// The codes in `list`, which are separated by commas, spaces or `+`.
pub fn codes(list: &str) -> Vec<&str> {
    list.split([',', '+', ' ']).filter(|c| !c.is_empty()).collect()
}

/// The lines of text in `img`, with their places. `languages`: codes from [`languages`],
/// the preferred first; empty: Vision detects the language.
pub fn read(img: &RgbaImage, languages: &str) -> Result<Vec<crate::ocr::Line>> {
    #[cfg(target_os = "macos")]
    {
        imp::read(img, languages)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (img, languages);
        anyhow::bail!("Apple Vision is only available on macOS")
    }
}

/// Vision's area (fractions of the picture, from the lower left) in pixels from the top left.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn pixels([x, y, w, h]: [f64; 4], (width, height): (u32, u32)) -> [f32; 4] {
    let (width, height) = (width as f64, height as f64);
    [x * width, (1.0 - y - h) * height, w * width, h * height].map(|v| v as f32)
}

#[cfg(target_os = "macos")]
mod imp {
    use crate::ocr::Line;
    use anyhow::{Result, anyhow, bail};
    use image::RgbaImage;
    use objc2::AnyThread;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2_foundation::{NSArray, NSData, NSDictionary, NSString};
    use objc2_vision::{VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel};

    fn request() -> Retained<VNRecognizeTextRequest> {
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        request
    }

    pub fn languages() -> Result<Vec<String>> {
        autoreleasepool(|_| {
            // SAFETY: asks the request what it can read.
            let found = unsafe { request().supportedRecognitionLanguagesAndReturnError() }.map_err(|e| anyhow!("{e}"))?;
            Ok(found.iter().map(|l| l.to_string()).collect())
        })
    }

    pub fn read(img: &RgbaImage, languages: &str) -> Result<Vec<Line>> {
        if img.width() == 0 || img.height() == 0 {
            return Ok(Vec::new());
        }
        let wanted = super::codes(languages);
        if !wanted.is_empty() {
            let known = self::languages()?;
            if let Some(unknown) = wanted.iter().find(|w| !known.iter().any(|k| k == *w)) {
                bail!("Apple Vision can't read {unknown:?} (it reads {})", known.join(", "));
            }
        }
        // Over white, so that text on a see-through background stays readable.
        let mut flat = img.clone();
        for p in flat.pixels_mut() {
            let a = p[3] as u32;
            for c in 0..3 {
                p[c] = ((p[c] as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
            }
            p[3] = 255;
        }
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(flat).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;

        autoreleasepool(|_| {
            let request = request();
            if wanted.is_empty() {
                request.setAutomaticallyDetectsLanguage(true);
            } else {
                let list: Vec<_> = wanted.iter().map(|w| NSString::from_str(w)).collect();
                request.setRecognitionLanguages(&NSArray::from_retained_slice(&list));
            }
            let handler = VNImageRequestHandler::initWithData_options(VNImageRequestHandler::alloc(), &NSData::with_bytes(&png), &NSDictionary::new());
            let basic: Retained<VNRequest> = Retained::into_super(Retained::into_super(request.clone()));
            handler.performRequests_error(&NSArray::from_retained_slice(&[basic])).map_err(|e| anyhow!("Apple Vision failed: {e}"))?;
            let mut lines = Vec::new();
            for found in request.results().iter().flat_map(|r| r.iter()) {
                let Some(best) = found.topCandidates(1).firstObject() else { continue };
                let text = best.string().to_string();
                if text.trim().is_empty() {
                    continue;
                }
                // SAFETY: reads where the observation is.
                let b = unsafe { found.boundingBox() };
                let area = super::pixels([b.origin.x, b.origin.y, b.size.width, b.size.height], img.dimensions());
                lines.push(Line { text, area, paragraph: false });
            }
            Ok(lines)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_split() {
        assert_eq!(codes("en-US, de-DE+zh-Hans"), ["en-US", "de-DE", "zh-Hans"]);
        assert!(codes(" ").is_empty());
    }

    #[test]
    fn areas_count_from_the_top() {
        assert_eq!(pixels([0.1, 0.7, 0.5, 0.2], (200, 100)), [20.0, 10.0, 100.0, 20.0]);
    }

    /// Vision needs no permission, so this also runs on a CI Mac.
    #[cfg(target_os = "macos")]
    #[test]
    fn reads_a_picture() {
        let img = image::load_from_memory(include_bytes!("../testdata/two-lines.png")).unwrap().to_rgba8();
        assert!(languages().iter().any(|l| l == "en-US"));
        let lines = read(&img, "en-US").unwrap();
        assert_eq!(crate::ocr::text_of(&lines, false), "Hello Captare 2026\nSecond line");
        let [x, y, w, h] = lines[0].area;
        assert!(x < 60.0 && y < 60.0 && w > 300.0 && h < 90.0, "{:?}", lines[0].area);
    }
}
