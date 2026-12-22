use snapline_core::effects::{EffectError, Font, TextRenderer};
use snapline_core::image::Image;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW, GdiFlush,
    SelectObject, SetBkMode, SetTextColor, ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CALCRECT,
    DT_EXPANDTABS, DT_NOPREFIX, FW_BOLD, FW_NORMAL, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS,
    TRANSPARENT,
};

const MAX_WIDTH: i32 = 8_192;
const MAX_HEIGHT: i32 = 8_192;
const MAX_UNITS: usize = 4_096;

#[derive(Debug, Clone, Copy, Default)]
pub struct GdiText;

struct Context(HDC);

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: the context was created by this value and is deleted once.
        let _ = unsafe { DeleteDC(self.0) };
    }
}

struct Selected<'a> {
    context: &'a Context,
    object: HGDIOBJ,
    previous: HGDIOBJ,
}

impl<'a> Selected<'a> {
    fn new(context: &'a Context, object: HGDIOBJ) -> Self {
        // SAFETY: both handles are live until this value is dropped.
        let previous = unsafe { SelectObject(context.0, object) };
        Self {
            context,
            object,
            previous,
        }
    }
}

impl Drop for Selected<'_> {
    fn drop(&mut self) {
        // SAFETY: the previous object is restored before the owned object is deleted once.
        unsafe {
            SelectObject(self.context.0, self.previous);
            let _ = DeleteObject(self.object);
        }
    }
}

fn create_font(font: &Font) -> HFONT {
    let family: Vec<u16> = font
        .family
        .encode_utf16()
        .take(31)
        .chain(std::iter::once(0))
        .collect();
    let weight = if font.bold { FW_BOLD } else { FW_NORMAL };
    // SAFETY: the family name is terminated and outlives the call.
    unsafe {
        CreateFontW(
            -(font.pixels() as i32),
            0,
            0,
            0,
            weight.0 as i32,
            u32::from(font.italic),
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            u32::from(DEFAULT_PITCH.0),
            PCWSTR::from_raw(family.as_ptr()),
        )
    }
}

impl TextRenderer for GdiText {
    fn render(&self, text: &str, font: &Font) -> Result<Image, EffectError> {
        let mut units: Vec<u16> = text.encode_utf16().take(MAX_UNITS).collect();
        if units.is_empty() {
            return Ok(Image::bgra(1, 1)?);
        }
        // SAFETY: a memory context compatible with the screen needs no input.
        let context = Context(unsafe { CreateCompatibleDC(None) });
        if context.0.is_invalid() {
            return Err(EffectError::Text);
        }
        let handle = create_font(font);
        if handle.is_invalid() {
            return Err(EffectError::Text);
        }
        let _font = Selected::new(&context, handle.into());
        let flags = DT_NOPREFIX | DT_EXPANDTABS;
        let mut area = RECT::default();
        // SAFETY: the context, text and rectangle are live for the call.
        unsafe { DrawTextW(context.0, &mut units, &mut area, flags | DT_CALCRECT) };
        let width = (area.right - area.left).clamp(1, MAX_WIDTH);
        let height = (area.bottom - area.top).clamp(1, MAX_HEIGHT);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        // SAFETY: the header describes a top-down 32-bit bitmap and the out pointer is valid.
        let bitmap =
            unsafe { CreateDIBSection(Some(context.0), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
                .map_err(|_| EffectError::Text)?;
        let _bitmap = Selected::new(&context, bitmap.into());
        if bits.is_null() {
            return Err(EffectError::Text);
        }
        let mut area = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        // SAFETY: the context holds the live font and bitmap, and the buffers outlive the calls.
        unsafe {
            SetTextColor(context.0, COLORREF(0x00FF_FFFF));
            SetBkMode(context.0, TRANSPARENT);
            DrawTextW(context.0, &mut units, &mut area, flags);
            let _ = GdiFlush();
        }
        let mut image = Image::bgra(width as u32, height as u32)?;
        let length = image.pixels().len();
        // SAFETY: the section holds width by height 32-bit pixels, the same size as the image.
        let drawn = unsafe { std::slice::from_raw_parts(bits.cast::<u8>(), length) };
        for (out, pixel) in image
            .pixels_mut()
            .chunks_exact_mut(4)
            .zip(drawn.chunks_exact(4))
        {
            let coverage = pixel[0].max(pixel[1]).max(pixel[2]);
            out.copy_from_slice(&[255, 255, 255, coverage]);
        }
        Ok(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_drawn_as_a_mask() {
        let small = GdiText.render("Snap", &Font::arial(12.0)).expect("text");
        let large = GdiText.render("Snap", &Font::arial(36.0)).expect("text");
        assert!(large.width() > small.width() && large.height() > small.height());
        assert!(small.pixels().chunks_exact(4).any(|pixel| pixel[3] == 255));
        assert!(small.pixels().chunks_exact(4).any(|pixel| pixel[3] == 0));
    }
}
