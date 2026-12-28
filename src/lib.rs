#![deny(clippy::all)]

use std::panic::{catch_unwind, AssertUnwindSafe};

use iris::{
  compare_buffers, compare_files, fingerprint_png, AlignedRows, Antialiasing, Comparison, Mask,
  Options, Rect, Tier, WordChange,
};
use napi::bindgen_prelude::{Buffer, Either, Object, ToNapiValue};
use napi::Env;
use napi_derive::napi;
use sha2::{Digest, Sha256};

/* --------------------------------- options --------------------------------- */

/// One sensitivity level. Every tier is evaluated in the same scan.
#[napi(object, js_name = "Tier")]
pub struct JsTier {
  /// Colour distance a pixel must exceed to count: 0 is strict, 1 accepts
  /// everything.
  pub threshold: f64,
  /// Share of the image that must differ, between 0 and 1, for the tier to
  /// report anything. Defaults to 0.
  pub min_score: Option<f64>,
  /// Caps `minScore` at this many pixels.
  pub max_ignored_pixels: Option<f64>,
}

#[napi(object, js_name = "DiffOptions")]
pub struct JsDiffOptions {
  /// Sensitivity between 0 and 1: 0 is strict, 0.5 the default. Scales the
  /// two built-in tiers. Ignored when `tiers` is given.
  pub threshold: Option<f64>,
  /// Replace the built-in tiers.
  pub tiers: Option<Vec<JsTier>>,
  /// How rendering noise is told from change. `"classic"` (the default, also
  /// `true`) is the detector of pixelmatch and odiff: masks, and so
  /// fingerprints, are the ones Argos has always produced. `"subpixel"` asks
  /// whether both images can be the same edge or thin stroke rendered less
  /// than a pixel apart: it sees through noise the classic detector reports
  /// (text over a gradient, re-hinted fonts, compression artefacts) and
  /// reports changes it forgives (a recoloured label, a one pixel move).
  /// `false` counts every differing pixel.
  #[napi(ts_type = "boolean | 'classic' | 'subpixel'")]
  pub antialiasing: Option<Either<bool, String>>,
  /// Report scores as computed instead of rounding them to a hundredth of a
  /// percent first. Rounding is the default because it is what Argos has
  /// always done; it hides changes under 0.005% of the image.
  pub exact_score: Option<bool>,
  /// Compute the fingerprint of the mask. Defaults to true.
  pub fingerprint: Option<bool>,
  /// Look for content that moved rather than changed. Defaults to true.
  pub shifts: Option<bool>,
  /// Fewest rows of content that must move together to count as a shift:
  /// rows of plain background, which fit anywhere, do not count. Defaults
  /// to 4.
  pub min_shift_rows: Option<u32>,
  /// Line up the two images of a shift, in `shift.alignment`, and compute
  /// the mask of the rows as they are paired. Defaults to false, or to true
  /// when `alignedOutput` is given.
  pub alignment: Option<bool>,
  /// Tell which words changed, in the parts of the diff that are text, in
  /// `words`. Defaults to false.
  pub words: Option<bool>,
  /// Refuse to compare when the larger width times the larger height exceeds
  /// this many pixels. Checked from the image headers, before anything is
  /// decoded. A comparison holds both images, 4 bytes a pixel each, and a
  /// quarter of a byte per pixel of the canvas besides.
  pub max_pixels: Option<f64>,
  /// Threads the comparison may use on top of the one decoding the second
  /// image. Defaults to up to four for images over a megapixel.
  pub threads: Option<u32>,
  /// Where to write the mask, as a PNG, when the images differ. Without it
  /// the PNG is returned in `mask.data`.
  pub output: Option<String>,
  /// Where to write the mask of a shift's alignment, as a PNG, which turns
  /// `alignment` on unless it is set to false. Without it the PNG is
  /// returned in `shift.alignment.mask.data`. Nothing is written when there
  /// is no alignment, and a file already there stays.
  pub aligned_output: Option<String>,
}

/// Where to write the masks, when they are not returned.
#[derive(Default)]
struct Outputs {
  mask: Option<String>,
  aligned_mask: Option<String>,
}

fn build_options(js: Option<JsDiffOptions>) -> napi::Result<(Options, Outputs)> {
  let Some(js) = js else {
    return Ok((Options::default(), Outputs::default()));
  };

  let mut options = Options::sensitivity(js.threshold.unwrap_or(0.5));
  if let Some(tiers) = js.tiers {
    options.tiers = tiers
      .into_iter()
      .map(|tier| Tier {
        threshold: tier.threshold,
        min_score: tier.min_score.unwrap_or(0.0),
        max_ignored_pixels: tier.max_ignored_pixels,
      })
      .collect();
  }
  if let Some(antialiasing) = js.antialiasing {
    options.antialiasing = match antialiasing {
      Either::A(false) => Antialiasing::Off,
      Either::A(true) => Antialiasing::Classic,
      Either::B(name) => match name.as_str() {
        "classic" => Antialiasing::Classic,
        "subpixel" => Antialiasing::Subpixel,
        other => {
          return Err(napi::Error::from_reason(format!(
          "invalid options: unknown antialiasing \"{other}\", expected \"classic\" or \"subpixel\""
        )))
        }
      },
    };
  }
  if let Some(threads) = js.threads {
    options.threads = threads as usize;
  }
  if js.exact_score == Some(true) {
    options.percent_decimals = None;
  }
  if let Some(fingerprint) = js.fingerprint {
    options.fingerprint = fingerprint;
  }
  if let Some(shifts) = js.shifts {
    options.shifts = shifts;
  }
  if let Some(min_shift_rows) = js.min_shift_rows {
    options.min_shift_rows = min_shift_rows;
  }
  // Saying where to write the aligned mask asks for it.
  options.alignment = js.alignment.unwrap_or(js.aligned_output.is_some());
  options.words = js.words.unwrap_or(false);
  if let Some(max_pixels) = js.max_pixels {
    options.max_pixels = Some(max_pixels.max(0.0) as u64);
  }
  let outputs = Outputs {
    mask: js.output,
    aligned_mask: js.aligned_output,
  };
  Ok((options, outputs))
}

/* ---------------------------------- result --------------------------------- */

#[napi(object, js_name = "Rect")]
pub struct JsRect {
  pub x: u32,
  pub y: u32,
  pub width: u32,
  pub height: u32,
}

impl From<Rect> for JsRect {
  fn from(rect: Rect) -> Self {
    Self {
      x: rect.x,
      y: rect.y,
      width: rect.width,
      height: rect.height,
    }
  }
}

#[napi(object, js_name = "TierResult")]
pub struct JsTierResult {
  pub threshold: f64,
  /// Pixels over the tier's colour threshold, anti-aliasing excluded.
  pub diff_pixels: f64,
  /// `diffPixels` as a share of the image.
  pub score: f64,
  /// Whether the score reaches the tier's floor.
  pub reported: bool,
}

#[napi(object, js_name = "DiffMask")]
pub struct JsMask {
  /// Where the PNG was written, when `output` was given.
  pub path: Option<String>,
  /// The PNG itself, when it was not.
  pub data: Option<Buffer>,
  /// SHA-256 of the PNG, in hexadecimal: its content address.
  pub sha256: String,
  /// Size of the PNG in bytes.
  pub byte_length: u32,
  /// Smallest rectangle holding every differing pixel.
  pub bounds: JsRect,
}

/// Consecutive rows of an image, and where they start in the aligned view.
#[napi(object, js_name = "AlignedRows")]
pub struct JsAlignedRows {
  /// First of the rows in the image.
  pub source_y: u32,
  /// First of the rows in the aligned view.
  pub y: u32,
  pub height: u32,
}

impl From<AlignedRows> for JsAlignedRows {
  fn from(rows: AlignedRows) -> Self {
    Self {
      source_y: rows.source_y,
      y: rows.y,
      height: rows.height,
    }
  }
}

/// The two images of a shift lined up, as the split view of a text diff
/// lines up two files: each image is cut where the other has rows it lacks,
/// and left blank there.
#[napi(object, js_name = "ShiftAlignment")]
pub struct JsShiftAlignment {
  /// Rows of the aligned view.
  pub height: u32,
  /// The rows of each image, top to bottom. Rows of the view an image does
  /// not fill are blank.
  pub base: Vec<JsAlignedRows>,
  pub head: Vec<JsAlignedRows>,
  /// The pixels that differ between the rows as they are paired, movement
  /// left out: as wide as the diff's mask, `height` rows tall. Rows facing
  /// a blank hold none. Unlike the diff's mask, it is there even when no
  /// pixel differs, for a viewer to draw either way: `bounds` is then empty.
  pub mask: JsMask,
}

/// A block of rows found elsewhere in the head image.
#[napi(object, js_name = "ShiftSegment")]
pub struct JsShiftSegment {
  pub x: u32,
  pub width: u32,
  pub base_y: u32,
  pub head_y: u32,
  pub height: u32,
  /// `headY - baseY`: positive when the block moved down.
  pub dy: i32,
  /// Columns the block moved by, positive when it moved right: in the base
  /// image it was at `x - dx`.
  pub dx: i32,
}

#[napi(object, js_name = "Shift")]
pub struct JsShift {
  /// Blocks that moved, top to bottom.
  pub segments: Vec<JsShiftSegment>,
  /// Rows of the head image with no counterpart in the base image.
  pub inserted: Vec<JsRect>,
  /// Rows of the base image with no counterpart in the head image.
  pub removed: Vec<JsRect>,
  /// Areas of the mask that differ only because content moved, none
  /// overlapping another: leave them out of the mask and what is left is
  /// what changed.
  pub hidden: Vec<JsRect>,
  /// Pixels of the mask in `hidden`.
  pub shifted_pixels: f64,
  /// The two images lined up, when cutting them across their whole width
  /// puts everything that moved side by side. A column that stayed put
  /// beside content that moved, or columns pushed by different amounts,
  /// leave none.
  pub alignment: Option<JsShiftAlignment>,
}

/// A text of which some words changed, as a text diff would tell.
#[napi(object, js_name = "WordChange")]
pub struct JsWordChange {
  /// Where the mask marks this text, line by line: leave these areas out of
  /// it and mark the words instead. A line is in several where something
  /// that is no word differs between two of them. In the mask of
  /// `shift.alignment` when there is one, in the diff's own otherwise. They
  /// never overlap.
  pub hidden: Vec<JsRect>,
  /// Words of the base image the head image no longer has. Words in a row
  /// are one rectangle.
  pub removed: Vec<JsRect>,
  /// Words of the head image the base image did not have.
  pub added: Vec<JsRect>,
  /// Where `removed` words were in the head image, when none took their
  /// place: the space between the words now on either side, or the end of the
  /// first of them when they are columns apart.
  pub cut: Vec<JsRect>,
}

impl From<WordChange> for JsWordChange {
  fn from(change: WordChange) -> Self {
    let rects = |rects: Vec<Rect>| rects.into_iter().map(JsRect::from).collect();
    Self {
      hidden: rects(change.hidden),
      removed: rects(change.removed),
      added: rects(change.added),
      cut: rects(change.cut),
    }
  }
}

#[napi(object, js_name = "DiffResult")]
pub struct JsDiffResult {
  /// Share of the image that differs, 0 when the images are the same.
  pub score: f64,
  /// Size of the canvas the images were compared on, and of the mask: the
  /// larger width and the larger height.
  pub width: u32,
  pub height: u32,
  /// Number of pixels in the mask.
  pub diff_pixels: f64,
  /// Differing pixels left out for being anti-aliasing.
  pub antialiased_pixels: f64,
  /// Index of the tier the result comes from.
  pub tier: Option<u32>,
  /// What each tier saw, in the order they were given.
  pub tiers: Vec<JsTierResult>,
  /// Stable identifier of the change, equal for diffs that look alike.
  pub fingerprint: Option<String>,
  /// The pixels that differ, when the images differ.
  pub mask: Option<JsMask>,
  /// Content that moved rather than changed, when there is any.
  pub shift: Option<JsShift>,
  /// Texts some words of which changed, top to bottom. Only there when asked
  /// for, with `words`.
  pub words: Option<Vec<JsWordChange>>,
}

/// A mask encoded as a PNG, ready to cross into JavaScript.
struct Encoded {
  png: Vec<u8>,
  sha256: String,
  /// Where the PNG was written, when it was.
  path: Option<String>,
  bounds: Rect,
}

impl Encoded {
  /// Encode `mask`, and write it to `path` when there is one.
  fn new(mask: &Mask, path: Option<String>) -> napi::Result<Self> {
    let png = mask.to_png().map_err(to_napi)?;
    if let Some(path) = &path {
      std::fs::write(path, &png)
        .map_err(|error| napi::Error::from_reason(format!("{path}: {error}")))?;
    }
    Ok(Self {
      sha256: hex(&Sha256::digest(&png)),
      png,
      path,
      bounds: mask.bounds().unwrap_or(Rect {
        x: 0,
        y: 0,
        width: 0,
        height: 0,
      }),
    })
  }
}

impl From<Encoded> for JsMask {
  fn from(encoded: Encoded) -> Self {
    Self {
      byte_length: encoded.png.len() as u32,
      data: encoded.path.is_none().then(|| encoded.png.into()),
      path: encoded.path,
      sha256: encoded.sha256,
      bounds: encoded.bounds.into(),
    }
  }
}

/// A comparison with its masks already encoded, ready to cross into
/// JavaScript.
pub struct Outcome {
  comparison: Comparison,
  mask: Option<Encoded>,
  aligned_mask: Option<Encoded>,
}

fn into_js(outcome: Outcome) -> JsDiffResult {
  let Outcome {
    comparison,
    mask,
    aligned_mask,
  } = outcome;
  let mask = mask.map(JsMask::from);

  JsDiffResult {
    score: comparison.score,
    width: comparison.width,
    height: comparison.height,
    diff_pixels: comparison.diff_pixels as f64,
    antialiased_pixels: comparison.antialiased_pixels as f64,
    tier: comparison.tier.map(|tier| tier as u32),
    tiers: comparison
      .tiers
      .iter()
      .map(|tier| JsTierResult {
        threshold: tier.threshold,
        diff_pixels: tier.diff_pixels as f64,
        score: tier.score,
        reported: tier.reported,
      })
      .collect(),
    fingerprint: comparison.fingerprint,
    mask,
    words: comparison
      .words
      .map(|words| words.into_iter().map(Into::into).collect()),
    shift: comparison.shift.map(|shift| JsShift {
      segments: shift
        .segments
        .iter()
        .map(|segment| JsShiftSegment {
          x: segment.x,
          width: segment.width,
          base_y: segment.base_y,
          head_y: segment.head_y,
          height: segment.height,
          dy: segment.dy() as i32,
          dx: segment.dx as i32,
        })
        .collect(),
      inserted: shift.inserted.into_iter().map(JsRect::from).collect(),
      removed: shift.removed.into_iter().map(JsRect::from).collect(),
      hidden: shift.hidden.into_iter().map(JsRect::from).collect(),
      shifted_pixels: shift.shifted_pixels as f64,
      alignment: shift
        .alignment
        .zip(aligned_mask)
        .map(|(alignment, mask)| JsShiftAlignment {
          height: alignment.height,
          base: alignment.base.into_iter().map(Into::into).collect(),
          head: alignment.head.into_iter().map(Into::into).collect(),
          mask: mask.into(),
        }),
    }),
  }
}

/* ----------------------------------- tasks ---------------------------------- */

fn to_napi(error: iris::Error) -> napi::Error {
  napi::Error::from_reason(error.to_string())
}

/// Run `work`, turning a panic into an exception instead of taking the
/// process down with it.
fn guarded<T>(work: impl FnOnce() -> napi::Result<T>) -> napi::Result<T> {
  catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|panic| {
    let message = panic
      .downcast_ref::<&str>()
      .map(|message| message.to_string())
      .or_else(|| panic.downcast_ref::<String>().cloned())
      .unwrap_or_else(|| "unknown error".to_string());
    Err(napi::Error::from_reason(format!(
      "iris panicked: {message}"
    )))
  })
}

pub enum Input {
  Path(String),
  Bytes(Buffer),
}

impl From<Either<String, Buffer>> for Input {
  fn from(input: Either<String, Buffer>) -> Self {
    match input {
      Either::A(path) => Input::Path(path),
      Either::B(bytes) => Input::Bytes(bytes),
    }
  }
}

impl Input {
  fn read(&self) -> napi::Result<std::borrow::Cow<'_, [u8]>> {
    match self {
      Input::Bytes(bytes) => Ok(std::borrow::Cow::Borrowed(&bytes[..])),
      Input::Path(path) => std::fs::read(path)
        .map(std::borrow::Cow::Owned)
        .map_err(|error| napi::Error::from_reason(format!("{path}: {error}"))),
    }
  }
}

/// Run `work` on a thread of its own and settle a promise with its result.
///
/// Not an `AsyncTask`: those run on libuv's thread pool, which has four
/// threads by default and also serves the process's file system calls, DNS
/// lookups, zlib and crypto. A comparison holds its thread from the first
/// byte decoded to the last one written, and two of them would leave the
/// rest of a server queueing for the other two.
fn spawn<'env, T, J>(
  env: &'env Env,
  work: impl FnOnce() -> napi::Result<T> + Send + 'static,
  into_js: fn(T) -> J,
) -> napi::Result<Object<'env>>
where
  T: Send + 'static,
  J: ToNapiValue + 'static,
{
  let (deferred, promise) =
    env.create_deferred::<J, Box<dyn FnOnce(Env) -> napi::Result<J> + Send>>()?;
  std::thread::Builder::new()
    .name("iris".into())
    .spawn(move || match guarded(work) {
      Ok(value) => deferred.resolve(Box::new(move |_| Ok(into_js(value)))),
      Err(error) => deferred.reject(error),
    })
    .map_err(|error| napi::Error::from_reason(format!("cannot start a thread: {error}")))?;
  Ok(promise)
}

fn run_diff(base: Input, head: Input, options: Option<JsDiffOptions>) -> napi::Result<Outcome> {
  let (options, outputs) = build_options(options)?;
  let comparison = match (&base, &head) {
    (Input::Path(base), Input::Path(head)) => compare_files(base, head, &options),
    (base, head) => compare_buffers(&base.read()?, &head.read()?, &options),
  }
  .map_err(to_napi)?;

  // An empty mask is no mask: the images do not differ.
  let mask = comparison
    .mask
    .as_ref()
    .filter(|mask| mask.bounds().is_some())
    .map(|mask| Encoded::new(mask, outputs.mask))
    .transpose()?;
  let aligned_mask = comparison
    .shift
    .as_ref()
    .and_then(|shift| shift.alignment.as_ref())
    .map(|alignment| Encoded::new(&alignment.mask, outputs.aligned_mask))
    .transpose()?;

  Ok(Outcome {
    comparison,
    mask,
    aligned_mask,
  })
}

fn hex(bytes: &[u8]) -> String {
  use std::fmt::Write;
  bytes
    .iter()
    .fold(String::with_capacity(bytes.len() * 2), |mut hex, byte| {
      let _ = write!(hex, "{byte:02x}");
      hex
    })
}

/// Compare two images, given as file paths or as encoded buffers (PNG, JPEG
/// or WebP), in one pass: score, mask, fingerprint and layout shifts.
#[napi(ts_return_type = "Promise<DiffResult>")]
pub fn diff<'env>(
  env: &'env Env,
  base: Either<String, Buffer>,
  head: Either<String, Buffer>,
  options: Option<JsDiffOptions>,
) -> napi::Result<Object<'env>> {
  let (base, head) = (Input::from(base), Input::from(head));
  spawn(env, move || run_diff(base, head, options), into_js)
}

/// Fingerprint of a diff mask stored as a PNG: one written by `diff`, or a
/// legacy mask with opaque red pixels on a transparent background. Returns
/// the same value as `@argos-ci/mask-fingerprint`.
#[napi(ts_return_type = "Promise<string>")]
pub fn fingerprint_diff<'env>(
  env: &'env Env,
  png: Either<String, Buffer>,
) -> napi::Result<Object<'env>> {
  let input = Input::from(png);
  spawn(
    env,
    move || fingerprint_png(&input.read()?).map_err(to_napi),
    |fingerprint| fingerprint,
  )
}
