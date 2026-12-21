--[=[
	@class Image

	An image that can be decoded from bytes, transformed, and encoded back.

	Transformation methods return a new `Image` and leave the original
	untouched; only `set_pixel` mutates in place.

	Fields:

	- `width` -- The width of the image in pixels.
	- `height` -- The height of the image in pixels.
	- `format` -- The format the image was decoded from (`"png"`, `"jpeg"`,
	  `"gif"`, ...), or `nil` for images created with `image.new`.
]=]

--[=[
	@within Image
	@tag Type

	A single pixel. Each channel is a number from `0` to `255`.

	Channels that are omitted default to `0`, except `a` which defaults to
	`255` (opaque).
]=]
export type Rgba = {
	r: number,
	g: number,
	b: number,
	a: number,
}

--[=[
	@within Image
	@tag Type

	Resampling filter used by `Image:resize`. Defaults to `"lanczos3"`.

	- `"nearest"` -- Nearest neighbor, fastest, no smoothing.
	- `"triangle"` -- Linear interpolation.
	- `"catmullrom"` -- Catmull-Rom cubic.
	- `"gaussian"` -- Gaussian.
	- `"lanczos3"` -- Lanczos with a window of 3, highest quality.
]=]
export type FilterType = "nearest" | "triangle" | "catmullrom" | "gaussian" | "lanczos3"

--[=[
	@within Image
	@tag Type

	Image format, as accepted by `image.encode`, `Image:to_bytes` and
	`Image:save`.
]=]
export type ImageFormat = "png" | "jpeg" | "gif" | "bmp"

--[=[
	@within Image
	@tag Type

	Options for `image.encode`:

	- `quality` -- Encoder quality from `1` to `100`. Only used by
	  `"jpeg"`; other formats ignore it.
]=]
export type EncodeOptions = {
	quality: number?,
}

local Image = {
	width = 0,
	height = 0,
	format = nil :: string?,
}

--[=[
	@within Image
	@tag Method

	Resizes the image to exactly the given width and height.

	@param width -- The new width in pixels
	@param height -- The new height in pixels
	@param filter -- The resampling filter to use, see `FilterType`
	@return Image -- The resized image

	### Errors

	Throws if a dimension is zero or the filter name is unknown.
]=]
function Image.resize(self: Image, width: number, height: number, filter: FilterType?): Image
	return nil :: any
end

--[=[
	@within Image
	@tag Method

	Cuts a rectangle out of the image.

	@param x -- The left edge of the rectangle
	@param y -- The top edge of the rectangle
	@param width -- The width of the rectangle
	@param height -- The height of the rectangle
	@return Image -- The cropped image

	### Errors

	Throws if a dimension is zero or the rectangle leaves the image.
]=]
function Image.crop(self: Image, x: number, y: number, width: number, height: number): Image
	return nil :: any
end

--[=[
	@within Image
	@tag Method

	Rotates the image 90 degrees clockwise.

	@return Image -- The rotated image
]=]
function Image.rotate90(self: Image): Image
	return nil :: any
end

--[=[
	@within Image
	@tag Method

	Rotates the image 180 degrees.

	@return Image -- The rotated image
]=]
function Image.rotate180(self: Image): Image
	return nil :: any
end

--[=[
	@within Image
	@tag Method

	Rotates the image 270 degrees clockwise.

	@return Image -- The rotated image
]=]
function Image.rotate270(self: Image): Image
	return nil :: any
end

--[=[
	@within Image
	@tag Method

	Flips the image horizontally (left to right).

	@return Image -- The flipped image
]=]
function Image.flip_horizontal(self: Image): Image
	return nil :: any
end

--[=[
	@within Image
	@tag Method

	Flips the image vertically (top to bottom).

	@return Image -- The flipped image
]=]
function Image.flip_vertical(self: Image): Image
	return nil :: any
end

--[=[
	@within Image
	@tag Method

	Converts the image to grayscale.

	@return Image -- The grayscale image
]=]
function Image.grayscale(self: Image): Image
	return nil :: any
end

--[=[
	@within Image
	@tag Method

	Applies a Gaussian blur. A sigma of zero returns a copy unchanged.

	@param sigma -- The blur strength
	@return Image -- The blurred image

	### Errors

	Throws if sigma is negative, NaN or infinite.
]=]
function Image.blur(self: Image, sigma: number): Image
	return nil :: any
end

--[=[
	@within Image
	@tag Method

	Brightens every pixel. Negative values darken instead.

	@param value -- The amount to add to each channel
	@return Image -- The brightened image
]=]
function Image.brighten(self: Image, value: number): Image
	return nil :: any
end

--[=[
	@within Image
	@tag Method

	Reads one pixel.

	@param x -- The horizontal coordinate, starting at 0
	@param y -- The vertical coordinate, starting at 0
	@return Rgba -- The pixel channels

	### Errors

	Throws if the coordinates are outside the image.
]=]
function Image.get_pixel(self: Image, x: number, y: number): Rgba
	return nil :: any
end

--[=[
	@within Image
	@tag Method

	Writes one pixel, mutating the image.

	@param x -- The horizontal coordinate, starting at 0
	@param y -- The vertical coordinate, starting at 0
	@param color -- The pixel channels to write

	### Errors

	Throws if the coordinates are outside the image.
]=]
function Image.set_pixel(self: Image, x: number, y: number, color: Rgba): ()
	return nil :: any
end

--[=[
	@within Image
	@tag Method

	Saves the image to a file. Without an explicit format the format is
	derived from the file extension.

	@param path -- The path to write to
	@param format -- The format to encode as, overriding the extension

	### Errors

	Throws if the format is unsupported or the file cannot be written.
]=]
function Image.save(self: Image, path: string, format: ImageFormat?): ()
	return nil :: any
end

--[=[
	@within Image
	@tag Method

	Encodes the image to bytes.

	@param format -- The format to encode as
	@return buffer -- The encoded bytes

	### Errors

	Throws if the format is unsupported or encoding fails.
]=]
function Image.to_bytes(self: Image, format: ImageFormat): buffer
	return nil :: any
end

--[=[
	@within Image
	@tag Method

	Returns an independent copy of the image.

	@return Image -- The copy
]=]
function Image.clone(self: Image): Image
	return nil :: any
end

export type Image = typeof(Image)

--[=[
	@class image

	Built-in library for decoding, transforming and encoding images.

	Supported formats are PNG, JPEG, GIF and BMP.

	### Example usage

	```lua
	local image = require("@sol/image")

	local img = image.decode(png_bytes)
	print(img.width, img.height, img.format)

	local small = img:resize(64, 64, "nearest")
	local pixel = small:get_pixel(0, 0)
	print(pixel.r, pixel.g, pixel.b, pixel.a)

	local bytes = image.encode(small, "png")
	```
]=]
local image = {}

--[=[
	@within image
	@tag Constructor

	Creates a new blank image.

	@param width -- The width in pixels
	@param height -- The height in pixels
	@param fill -- The color to fill with, transparent black when omitted
	@return Image -- The new image

	### Errors

	Throws if a dimension is zero.
]=]
function image.new(width: number, height: number, fill: Rgba?): Image
	return nil :: any
end

--[=[
	@within image
	@tag Function

	Decodes an image from memory, guessing the format from the bytes.

	@param bytes -- The encoded image data, as a string or a buffer
	@return Image -- The decoded image

	### Errors

	Throws if the format is unknown, unsupported, or the data is corrupt.
]=]
function image.decode(bytes: string | buffer): Image
	return nil :: any
end

--[=[
	@within image
	@tag Function

	Encodes an image to bytes.

	@param img -- The image to encode
	@param format -- The format to encode as
	@param options -- Optional encoder settings, see `EncodeOptions`
	@return buffer -- The encoded bytes

	### Errors

	Throws if the format is unsupported or encoding fails.
]=]
function image.encode(img: Image, format: ImageFormat, options: EncodeOptions?): buffer
	return nil :: any
end

return image
