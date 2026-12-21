use std::io::Cursor;

use image::{
    DynamicImage, GenericImage, GenericImageView, ImageFormat, Rgba, codecs::jpeg::JpegEncoder,
    imageops::FilterType,
};
use mlua::prelude::*;

/**
    An [`image::DynamicImage`] that can be used from Lua.

    Every transformation returns a new `LuaImage`; only `set_pixel`
    mutates in place. `format` records the format the pixels were decoded
    from, and is `None` for images created with `image.new`.
*/
#[derive(Clone, Debug)]
pub struct LuaImage {
    inner: DynamicImage,
    format: Option<ImageFormat>,
}

impl LuaImage {
    /**
        Creates a blank image, filled with `fill` or transparent black.

        # Errors

        Errors when a dimension is zero or the fill color is invalid.
    */
    pub(crate) fn new(width: u32, height: u32, fill: Option<&LuaTable>) -> LuaResult<Self> {
        check_dimension(width, "new", 1, "width")?;
        check_dimension(height, "new", 2, "height")?;
        let color = match fill {
            Some(fill) => parse_color(fill, "new", 3)?,
            None => Rgba([0, 0, 0, 0]),
        };
        let buffer = image::RgbaImage::from_pixel(width, height, color);
        Ok(Self {
            inner: DynamicImage::ImageRgba8(buffer),
            format: None,
        })
    }

    /**
        Decodes an image from memory, guessing its format from the bytes.

        # Errors

        Errors when the format is unknown, unsupported, or the data is corrupt.
    */
    pub(crate) fn decode(bytes: &[u8]) -> LuaResult<Self> {
        let format = image::guess_format(bytes).map_err(decode_error)?;
        let inner = image::load_from_memory(bytes).map_err(decode_error)?;
        Ok(Self {
            inner,
            format: Some(format),
        })
    }

    /**
        Encodes the image to memory using the given format.

        `quality` only applies to JPEG, where it selects the encoder quality
        in the range 1-100; every other format ignores it.

        # Errors

        Errors when the encoder rejects the image or its color type.
    */
    pub(crate) fn encode_to_bytes(
        &self,
        format: ImageFormat,
        quality: Option<u8>,
    ) -> LuaResult<Vec<u8>> {
        let mut cursor = Cursor::new(Vec::new());
        let result = match (format, quality) {
            (ImageFormat::Jpeg, Some(quality)) => {
                // JPEG has no alpha channel, so encode RGB to keep the
                // quality option available on the dedicated encoder.
                let rgb = self.inner.to_rgb8();
                let mut encoder = JpegEncoder::new_with_quality(&mut cursor, quality);
                encoder.encode_image(&rgb)
            }
            _ => self.inner.write_to(&mut cursor, format),
        };
        result.map_err(|err| LuaError::RuntimeError(format!("failed to encode image: {err}")))?;
        Ok(cursor.into_inner())
    }

    /**
        Encodes the image to memory, parsing the format by name.

        # Errors

        Errors when the format name is unsupported or encoding fails.
    */
    pub(crate) fn encode_named(
        &self,
        name: &str,
        quality: Option<u8>,
        method: &str,
        index: usize,
    ) -> LuaResult<Vec<u8>> {
        let format = parse_format(name, method, index)?;
        self.encode_to_bytes(format, quality)
    }

    fn with_inner(&self, inner: DynamicImage) -> Self {
        Self {
            inner,
            format: self.format,
        }
    }

    /**
        Resizes the image to exactly `width` x `height`.

        # Errors

        Errors when a dimension is zero or the filter is unknown.
    */
    fn resize(&self, width: u32, height: u32, filter: Option<&str>) -> LuaResult<Self> {
        check_dimension(width, "resize", 2, "width")?;
        check_dimension(height, "resize", 3, "height")?;
        let filter = match filter {
            Some(name) => parse_filter(name).ok_or_else(|| {
                bad_argument(
                    "resize",
                    4,
                    format!(
                        "unknown filter '{name}' (expected nearest, triangle, catmullrom, gaussian or lanczos3)"
                    ),
                )
            })?,
            None => FilterType::Lanczos3,
        };
        Ok(self.with_inner(self.inner.resize_exact(width, height, filter)))
    }

    /**
        Cuts a rectangle out of the image.

        # Errors

        Errors when a dimension is zero or the rectangle leaves the image.
    */
    fn crop(&self, x: u32, y: u32, width: u32, height: u32) -> LuaResult<Self> {
        let image_width = self.inner.width();
        let image_height = self.inner.height();
        check_dimension(width, "crop", 4, "width")?;
        check_dimension(height, "crop", 5, "height")?;
        if u64::from(x) + u64::from(width) > u64::from(image_width) {
            return Err(bad_argument(
                "crop",
                2,
                format!(
                    "x + width ({}) exceeds image width ({image_width})",
                    u64::from(x) + u64::from(width)
                ),
            ));
        }
        if u64::from(y) + u64::from(height) > u64::from(image_height) {
            return Err(bad_argument(
                "crop",
                3,
                format!(
                    "y + height ({}) exceeds image height ({image_height})",
                    u64::from(y) + u64::from(height)
                ),
            ));
        }
        Ok(self.with_inner(self.inner.crop_imm(x, y, width, height)))
    }

    fn rotate90(&self) -> Self {
        self.with_inner(self.inner.rotate90())
    }

    fn rotate180(&self) -> Self {
        self.with_inner(self.inner.rotate180())
    }

    fn rotate270(&self) -> Self {
        self.with_inner(self.inner.rotate270())
    }

    fn flip_horizontal(&self) -> Self {
        self.with_inner(self.inner.fliph())
    }

    fn flip_vertical(&self) -> Self {
        self.with_inner(self.inner.flipv())
    }

    fn grayscale(&self) -> Self {
        self.with_inner(self.inner.grayscale())
    }

    /**
        Applies a Gaussian blur. A sigma of zero is a no-op.

        # Errors

        Errors when sigma is negative, NaN or infinite.
    */
    fn blur(&self, sigma: f32) -> LuaResult<Self> {
        if !sigma.is_finite() || sigma < 0.0 {
            return Err(bad_argument(
                "blur",
                2,
                format!("sigma must be a non-negative finite number, got {sigma}"),
            ));
        }
        if sigma == 0.0 {
            return Ok(self.clone());
        }
        Ok(self.with_inner(self.inner.blur(sigma)))
    }

    fn brighten(&self, value: i32) -> Self {
        self.with_inner(self.inner.brighten(value))
    }

    fn check_pixel_bounds(&self, x: u32, y: u32, method: &str) -> LuaResult<()> {
        let width = self.inner.width();
        let height = self.inner.height();
        if x >= width {
            return Err(bad_argument(
                method,
                2,
                format!("x {x} out of bounds for image width {width}"),
            ));
        }
        if y >= height {
            return Err(bad_argument(
                method,
                3,
                format!("y {y} out of bounds for image height {height}"),
            ));
        }
        Ok(())
    }

    /**
        Reads one pixel as `[r, g, b, a]`.

        # Errors

        Errors when the coordinates are outside the image.
    */
    fn get_pixel(&self, x: u32, y: u32) -> LuaResult<[u8; 4]> {
        self.check_pixel_bounds(x, y, "get_pixel")?;
        Ok(self.inner.get_pixel(x, y).0)
    }

    /**
        Writes one pixel.

        # Errors

        Errors when the coordinates are outside the image.
    */
    fn set_pixel(&mut self, x: u32, y: u32, color: Rgba<u8>) -> LuaResult<()> {
        self.check_pixel_bounds(x, y, "set_pixel")?;
        self.inner.put_pixel(x, y, color);
        Ok(())
    }

    /**
        Saves the image to a file.

        Without an explicit format the format is derived from the file
        extension.

        # Errors

        Errors when the format is unsupported or the file cannot be written.
    */
    fn save(&self, path: &str, format: Option<&str>) -> LuaResult<()> {
        let result = match format {
            Some(name) => {
                let format = parse_format(name, "save", 3)?;
                self.inner.save_with_format(path, format)
            }
            None => self.inner.save(path),
        };
        result.map_err(|err| LuaError::RuntimeError(format!("failed to save image: {err}")))
    }
}

impl LuaUserData for LuaImage {
    fn add_fields<F: LuaUserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("width", |_, this| Ok(this.inner.width()));
        fields.add_field_method_get("height", |_, this| Ok(this.inner.height()));
        fields.add_field_method_get("format", |_, this| Ok(this.format.map(format_name)));

        fields.add_meta_field(LuaMetaMethod::Type, "Image");
    }

    fn add_methods<M: LuaUserDataMethods<Self>>(methods: &mut M) {
        methods.add_method(
            "resize",
            |_, this, (width, height, filter): (u32, u32, Option<String>)| {
                this.resize(width, height, filter.as_deref())
            },
        );

        methods.add_method(
            "crop",
            |_, this, (x, y, width, height): (u32, u32, u32, u32)| this.crop(x, y, width, height),
        );

        methods.add_method("rotate90", |_, this, ()| Ok(this.rotate90()));
        methods.add_method("rotate180", |_, this, ()| Ok(this.rotate180()));
        methods.add_method("rotate270", |_, this, ()| Ok(this.rotate270()));
        methods.add_method("flip_horizontal", |_, this, ()| Ok(this.flip_horizontal()));
        methods.add_method("flip_vertical", |_, this, ()| Ok(this.flip_vertical()));
        methods.add_method("grayscale", |_, this, ()| Ok(this.grayscale()));
        methods.add_method("blur", |_, this, sigma: f32| this.blur(sigma));
        methods.add_method("brighten", |_, this, value: i32| Ok(this.brighten(value)));

        methods.add_method("get_pixel", |lua, this, (x, y): (u32, u32)| {
            let [r, g, b, a] = this.get_pixel(x, y)?;
            let pixel = lua.create_table()?;
            pixel.set("r", r)?;
            pixel.set("g", g)?;
            pixel.set("b", b)?;
            pixel.set("a", a)?;
            Ok(pixel)
        });

        methods.add_method_mut(
            "set_pixel",
            |_, this, (x, y, color): (u32, u32, LuaTable)| {
                let color = parse_color(&color, "set_pixel", 4)?;
                this.set_pixel(x, y, color)
            },
        );

        methods.add_method(
            "save",
            |_, this, (path, format): (String, Option<String>)| this.save(&path, format.as_deref()),
        );

        methods.add_method("to_bytes", |lua, this, format: String| {
            let bytes = this.encode_named(&format, None, "to_bytes", 2)?;
            lua.create_buffer(bytes)
        });

        methods.add_method("clone", |_, this, ()| Ok(this.clone()));

        methods.add_meta_method(LuaMetaMethod::ToString, |_, this, ()| {
            Ok(format!(
                "Image({}x{})",
                this.inner.width(),
                this.inner.height()
            ))
        });
    }
}

/**
    Reads a `string | buffer` argument as owned bytes.
*/
pub(crate) fn bytes_argument(value: LuaValue, method: &str, index: usize) -> LuaResult<Vec<u8>> {
    match value {
        LuaValue::String(string) => Ok(string.as_bytes().to_vec()),
        LuaValue::Buffer(buffer) => Ok(buffer.to_vec()),
        other => Err(bad_argument(
            method,
            index,
            format!("string or buffer expected, got {}", other.type_name()),
        )),
    }
}

/**
    Borrows an `Image` userdata argument, cloning it out of the borrow.
*/
pub(crate) fn borrow_image(
    userdata: &LuaAnyUserData,
    method: &str,
    index: usize,
) -> LuaResult<LuaImage> {
    match userdata.borrow::<LuaImage>() {
        Ok(image) => Ok((*image).clone()),
        Err(LuaError::UserDataTypeMismatch) => {
            Err(bad_argument(method, index, "Image expected, got userdata"))
        }
        Err(err) => Err(err),
    }
}

/**
    Reads the optional `{ quality = number }` encode options.
*/
pub(crate) fn parse_quality(
    options: Option<&LuaTable>,
    method: &str,
    index: usize,
) -> LuaResult<Option<u8>> {
    let Some(options) = options else {
        return Ok(None);
    };
    match options.get::<Option<i64>>("quality")? {
        None => Ok(None),
        Some(quality) if (1..=100).contains(&quality) => Ok(Some(quality as u8)),
        Some(quality) => Err(bad_argument(
            method,
            index,
            format!("quality must be in range [1, 100], got {quality}"),
        )),
    }
}

fn parse_color(table: &LuaTable, method: &str, index: usize) -> LuaResult<Rgba<u8>> {
    let channel = |key: &str, default: u8| -> LuaResult<u8> {
        match table.get::<Option<f64>>(key)? {
            Some(value) if value.is_finite() => Ok(value.round().clamp(0.0, 255.0) as u8),
            Some(value) => Err(bad_argument(
                method,
                index,
                format!("'{key}' must be a finite number, got {value}"),
            )),
            None => Ok(default),
        }
    };
    Ok(Rgba([
        channel("r", 0)?,
        channel("g", 0)?,
        channel("b", 0)?,
        channel("a", 255)?,
    ]))
}

fn parse_filter(name: &str) -> Option<FilterType> {
    match name.to_ascii_lowercase().as_str() {
        "nearest" => Some(FilterType::Nearest),
        "triangle" => Some(FilterType::Triangle),
        "catmullrom" | "catmull_rom" | "catmull-rom" => Some(FilterType::CatmullRom),
        "gaussian" => Some(FilterType::Gaussian),
        "lanczos3" | "lanczos" => Some(FilterType::Lanczos3),
        _ => None,
    }
}

fn parse_format(name: &str, method: &str, index: usize) -> LuaResult<ImageFormat> {
    match name.to_ascii_lowercase().as_str() {
        "png" => Ok(ImageFormat::Png),
        "jpeg" | "jpg" => Ok(ImageFormat::Jpeg),
        "gif" => Ok(ImageFormat::Gif),
        "bmp" => Ok(ImageFormat::Bmp),
        other => Err(bad_argument(
            method,
            index,
            format!("unsupported image format '{other}' (expected png, jpeg, gif or bmp)"),
        )),
    }
}

fn format_name(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpeg",
        ImageFormat::Gif => "gif",
        ImageFormat::Bmp => "bmp",
        other => other.extensions_str().first().copied().unwrap_or("unknown"),
    }
}

fn check_dimension(value: u32, method: &str, index: usize, name: &str) -> LuaResult<u32> {
    if value == 0 {
        Err(bad_argument(
            method,
            index,
            format!("{name} must be greater than 0"),
        ))
    } else {
        Ok(value)
    }
}

fn bad_argument(method: &str, index: usize, message: impl std::fmt::Display) -> LuaError {
    LuaError::RuntimeError(format!("bad argument #{index} to '{method}' ({message})"))
}

fn decode_error(err: image::ImageError) -> LuaError {
    LuaError::RuntimeError(format!("failed to decode image: {err}"))
}

#[cfg(test)]
mod tests {
    use image::{ImageFormat, Rgba};
    use mlua::Lua;

    use super::*;

    fn png_bytes(image: &LuaImage) -> Vec<u8> {
        image
            .encode_to_bytes(ImageFormat::Png, None)
            .expect("png encoding should succeed")
    }

    #[test]
    fn png_roundtrip_in_memory() {
        let mut source = LuaImage::new(3, 2, None).expect("image should be created");
        source
            .set_pixel(0, 0, Rgba([255, 0, 0, 255]))
            .expect("pixel should be set");
        source
            .set_pixel(2, 1, Rgba([0, 128, 255, 64]))
            .expect("pixel should be set");

        let bytes = png_bytes(&source);
        let decoded = LuaImage::decode(&bytes).expect("png should decode");

        assert_eq!(decoded.format, Some(ImageFormat::Png));
        assert_eq!((decoded.inner.width(), decoded.inner.height()), (3, 2));
        assert_eq!(decoded.get_pixel(0, 0).unwrap(), [255, 0, 0, 255]);
        assert_eq!(decoded.get_pixel(2, 1).unwrap(), [0, 128, 255, 64]);
        assert_eq!(decoded.get_pixel(1, 0).unwrap(), [0, 0, 0, 0]);
    }

    #[test]
    fn decode_rejects_bad_bytes() {
        let err = LuaImage::decode(b"definitely not an image").unwrap_err();
        assert!(err.to_string().contains("failed to decode image:"));
    }

    #[test]
    fn pixel_roundtrip_and_bounds() {
        let mut image = LuaImage::new(2, 2, None).unwrap();
        image.set_pixel(1, 1, Rgba([1, 2, 3, 4])).unwrap();
        assert_eq!(image.get_pixel(1, 1).unwrap(), [1, 2, 3, 4]);

        let err = image.get_pixel(2, 0).unwrap_err();
        assert!(err.to_string().contains("bad argument #2 to 'get_pixel'"));
        let err = image.get_pixel(0, 2).unwrap_err();
        assert!(err.to_string().contains("bad argument #3 to 'get_pixel'"));
        let err = image.set_pixel(5, 5, Rgba([0, 0, 0, 0])).unwrap_err();
        assert!(err.to_string().contains("bad argument #2 to 'set_pixel'"));
    }

    #[test]
    fn crop_and_crop_bounds() {
        let mut image = LuaImage::new(4, 4, None).unwrap();
        image.set_pixel(1, 1, Rgba([9, 9, 9, 255])).unwrap();

        let cropped = image.crop(1, 1, 2, 2).unwrap();
        assert_eq!((cropped.inner.width(), cropped.inner.height()), (2, 2));
        assert_eq!(cropped.get_pixel(0, 0).unwrap(), [9, 9, 9, 255]);

        let err = image.crop(3, 0, 2, 1).unwrap_err();
        assert!(err.to_string().contains("bad argument #2 to 'crop'"));
        let err = image.crop(0, 3, 1, 2).unwrap_err();
        assert!(err.to_string().contains("bad argument #3 to 'crop'"));
        let err = image.crop(0, 0, 0, 1).unwrap_err();
        assert!(err.to_string().contains("bad argument #4 to 'crop'"));
    }

    #[test]
    fn rotate_four_times_is_identity() {
        let mut image = LuaImage::new(3, 2, None).unwrap();
        image.set_pixel(0, 0, Rgba([10, 20, 30, 255])).unwrap();
        image.set_pixel(2, 1, Rgba([40, 50, 60, 255])).unwrap();

        let rotated = image.rotate90();
        assert_eq!((rotated.inner.width(), rotated.inner.height()), (2, 3));

        let restored = image.rotate90().rotate90().rotate90().rotate90();
        for y in 0..2 {
            for x in 0..3 {
                assert_eq!(
                    restored.get_pixel(x, y).unwrap(),
                    image.get_pixel(x, y).unwrap()
                );
            }
        }
    }

    #[test]
    fn flips_swap_edges() {
        let mut image = LuaImage::new(2, 1, None).unwrap();
        image.set_pixel(0, 0, Rgba([1, 0, 0, 255])).unwrap();
        image.set_pixel(1, 0, Rgba([2, 0, 0, 255])).unwrap();

        let flipped = image.flip_horizontal();
        assert_eq!(flipped.get_pixel(0, 0).unwrap(), [2, 0, 0, 255]);
        assert_eq!(flipped.get_pixel(1, 0).unwrap(), [1, 0, 0, 255]);
    }

    #[test]
    fn resize_filters_and_errors() {
        let image = LuaImage::new(2, 2, None).unwrap();
        for filter in ["nearest", "triangle", "catmullrom", "gaussian", "lanczos3"] {
            let resized = image.resize(4, 6, Some(filter)).unwrap();
            assert_eq!((resized.inner.width(), resized.inner.height()), (4, 6));
        }
        let resized = image.resize(4, 6, None).unwrap();
        assert_eq!((resized.inner.width(), resized.inner.height()), (4, 6));

        let err = image.resize(4, 6, Some("box")).unwrap_err();
        assert!(err.to_string().contains("bad argument #4 to 'resize'"));
        let err = image.resize(0, 6, None).unwrap_err();
        assert!(err.to_string().contains("bad argument #2 to 'resize'"));
    }

    #[test]
    fn encoded_formats_roundtrip() {
        let mut image = LuaImage::new(4, 3, None).unwrap();
        image.set_pixel(0, 0, Rgba([200, 10, 10, 255])).unwrap();

        for format in [ImageFormat::Png, ImageFormat::Gif, ImageFormat::Bmp] {
            let bytes = image.encode_to_bytes(format, None).unwrap();
            let decoded = LuaImage::decode(&bytes).unwrap();
            assert_eq!(
                (decoded.inner.width(), decoded.inner.height()),
                (4, 3),
                "roundtrip for {format:?}"
            );
        }

        let jpeg = image.encode_to_bytes(ImageFormat::Jpeg, Some(80)).unwrap();
        let decoded = LuaImage::decode(&jpeg).unwrap();
        assert_eq!((decoded.inner.width(), decoded.inner.height()), (4, 3));
    }

    #[test]
    fn fill_color_channel_defaults() {
        let lua = Lua::new();
        let fill = lua.create_table().unwrap();
        fill.set("r", 10).unwrap();
        fill.set("g", 20).unwrap();
        fill.set("b", 30).unwrap();

        let image = LuaImage::new(1, 1, Some(&fill)).unwrap();
        assert_eq!(image.get_pixel(0, 0).unwrap(), [10, 20, 30, 255]);
    }
}
