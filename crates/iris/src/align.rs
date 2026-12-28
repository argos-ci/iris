//! Lining up the two images of a layout shift, as the split view of a text
//! diff lines up two files: each image is cut where the other has rows it
//! lacks and left blank there, so that content that moved sits side by side.
//!
//! The cuts come from the blocks the shift detection found: between two
//! blocks, the image with fewer rows is left blank for the difference. A cut
//! spans the whole width though, and a block only speaks for its own columns,
//! so the pairing is then checked row by row: every pixel of a row that
//! faces another row than its own must be content that moved by that much, a
//! change the report already holds, or the same within the mask's threshold.
//! A sidebar that stayed put while the page beside it moved, two columns
//! pushed by different amounts, blocks that swapped: no cut lines those up,
//! and there is no alignment.
//!
//! The mask is then computed again for the rows as they are paired, without
//! what the shift detection found to be movement. Rows left facing a blank
//! have nothing to differ from: the blank says they are new, or gone.

use crate::compare::scan_plane;
use crate::mask::{Mask, Rect};
use crate::shift::{matches, Input, ShiftReport, WINDOW};
use crate::view::View;

/// Consecutive rows of an image, and where they start in the aligned view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AlignedRows {
  /// First of the rows in the image.
  pub source_y: u32,
  /// First of the rows in the aligned view.
  pub y: u32,
  pub height: u32,
}

/// The two images of a shift, lined up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alignment {
  /// Rows of the aligned view.
  pub height: u32,
  /// The rows of each image, top to bottom. Rows of the view an image does
  /// not fill are blank: the other image has content there it lacks.
  pub base: Vec<AlignedRows>,
  pub head: Vec<AlignedRows>,
  /// The pixels that differ between the rows as they are paired, movement
  /// left out: as wide as the comparison's mask, `height` rows tall. Empty
  /// over the rows that face a blank.
  pub mask: Mask,
}

/// Rows of the aligned view: those of both images, or of one facing a
/// blank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Piece {
  /// First row in the aligned view.
  y: usize,
  /// First row in each image, `None` for a blank.
  base: Option<usize>,
  head: Option<usize>,
  rows: usize,
}

impl Piece {
  /// The rows of both images the piece pairs, when it pairs any.
  fn pair(&self) -> Option<(usize, usize)> {
    self.base.zip(self.head)
  }
}

/// A run of rows that keeps the same distance between the two images.
#[derive(Clone, Copy)]
struct Anchor {
  base_y: usize,
  head_y: usize,
  height: usize,
}

impl Anchor {
  fn dy(&self) -> isize {
    self.head_y as isize - self.base_y as isize
  }
}

/// The moved blocks, top to bottom, those side by side that moved by the
/// same amount as one. `None` when two of them cross, or moved by different
/// amounts over the same rows: no cut lines up both.
fn anchors(report: &ShiftReport) -> Option<Vec<Anchor>> {
  let mut anchors: Vec<Anchor> = Vec::new();
  // The report holds its segments top to bottom.
  for segment in &report.segments {
    let anchor = Anchor {
      base_y: segment.base_y as usize,
      head_y: segment.head_y as usize,
      height: segment.height as usize,
    };
    match anchors.last_mut() {
      Some(last) if anchor.head_y < last.head_y + last.height => {
        if anchor.dy() != last.dy() {
          return None;
        }
        last.height = last.height.max(anchor.head_y + anchor.height - last.head_y);
      }
      Some(last) if anchor.base_y < last.base_y + last.height => return None,
      _ => anchors.push(anchor),
    }
  }
  Some(anchors)
}

/// The first row `bands` cover in `start..end`.
fn first_band_row(bands: &[Rect], start: usize, end: usize) -> Option<usize> {
  bands
    .iter()
    .filter(|band| (band.y as usize) < end && (band.y + band.height) as usize > start)
    .map(|band| (band.y as usize).max(start))
    .min()
}

/// One image's side of the rows between two anchors.
struct Side<'a> {
  y: usize,
  rows: usize,
  /// Rows of the image with no counterpart in the other.
  alone: &'a [Rect],
}

/// Cut the two images into pieces: between two anchors, the image with
/// fewer rows is left blank for the difference. `faces(base, head, rows)`
/// says whether `rows` rows of the base image from `base` may face as many
/// of the head image from `head`; every pair of rows the pieces make is
/// checked with it, and when one does not hold there is no cut.
///
/// The blank goes where the rows on either side of it line up, as a text
/// diff keeps what two files share at the start and at the end of a change:
/// above the blank, the rows are paired as the anchor above pairs its own,
/// below it as the anchor below does. Between the longest run that lines up
/// from the top and the longest from the bottom, the blank faces the first
/// rows the other image is alone to have, or closes the gap when the report
/// holds none. When the shorter image has rows of its own there too,
/// content was replaced by taller content: the two are paired from the top
/// and the blank comes last, as a text diff pairs the lines of a block that
/// was rewritten.
fn pieces(
  report: &ShiftReport,
  base_rows: usize,
  head_rows: usize,
  faces: impl Fn(usize, usize, usize) -> bool,
) -> Option<Vec<Piece>> {
  let anchors = anchors(report)?;
  // Content that only moved sideways leaves nothing to line up, whatever
  // the heights of the two images.
  if anchors.iter().all(|anchor| anchor.dy() == 0) {
    return None;
  }
  let end = Anchor {
    base_y: base_rows,
    head_y: head_rows,
    height: 0,
  };
  let mut pieces: Vec<Piece> = Vec::new();
  let mut y = 0;
  let mut push = |base: Option<usize>, head: Option<usize>, rows: usize| {
    if rows == 0 {
      return;
    }
    // Rows that carry on from the last piece, in both images, belong to it:
    // the mask is then scanned across them in one go, with no seam.
    let follows = |last: &Piece| {
      let end = |start: Option<usize>| start.map(|start| start + last.rows);
      last.pair().is_some() && end(last.base) == base && end(last.head) == head
    };
    match pieces.last_mut() {
      Some(last) if follows(last) => last.rows += rows,
      _ => pieces.push(Piece {
        y,
        base,
        head,
        rows,
      }),
    }
    y += rows;
  };
  let (mut base_y, mut head_y) = (0, 0);
  for anchor in anchors.into_iter().chain([end]) {
    if anchor.base_y < base_y || anchor.head_y < head_y {
      return None;
    }
    let base = Side {
      y: base_y,
      rows: anchor.base_y - base_y,
      alone: &report.removed,
    };
    let head = Side {
      y: head_y,
      rows: anchor.head_y - head_y,
      alone: &report.inserted,
    };
    let head_is_long = head.rows > base.rows;
    let (short, long) = if head_is_long {
      (&base, &head)
    } else {
      (&head, &base)
    };
    let blank = long.rows - short.rows;
    // In the order of `push` and `faces`: base, then head.
    let order = |short: usize, long: usize| {
      if head_is_long {
        (short, long)
      } else {
        (long, short)
      }
    };
    let face = |short: usize, long: usize| {
      let (base, head) = order(short, long);
      faces(base, head, 1)
    };
    let top = (0..short.rows)
      .take_while(|&row| face(short.y + row, long.y + row))
      .count();
    let bottom = (0..short.rows)
      .rev()
      .take_while(|&row| face(short.y + row, long.y + blank + row))
      .count();
    if top + bottom < short.rows {
      return None;
    }
    let has_alone = |side: &Side| first_band_row(side.alone, side.y, side.y + side.rows);
    let before = match has_alone(long) {
      Some(row) if has_alone(short).is_none() => row - long.y,
      _ => short.rows,
    }
    .clamp(short.rows - bottom, top);
    let both = |short: usize, long: usize| {
      let (base, head) = order(short, long);
      (Some(base), Some(head))
    };
    let alone = |long: usize| {
      if head_is_long {
        (None, Some(long))
      } else {
        (Some(long), None)
      }
    };
    let (first, second) = both(short.y, long.y);
    push(first, second, before);
    let (first, second) = alone(long.y + before);
    push(first, second, blank);
    let (first, second) = both(short.y + before, long.y + before + blank);
    push(first, second, short.rows - before);
    if !faces(anchor.base_y, anchor.head_y, anchor.height) {
      return None;
    }
    push(Some(anchor.base_y), Some(anchor.head_y), anchor.height);
    base_y = anchor.base_y + anchor.height;
    head_y = anchor.head_y + anchor.height;
  }
  Some(pieces)
}

/// Where the blocks that moved by `dy` rows are in the head image. Those
/// that also moved sideways count too: once their rows are paired, what is
/// left of their move is the part the report found sideways, which is
/// movement as much as content that only slid across, and is left out of
/// the mask the same way.
fn moved(report: &ShiftReport, dy: i64) -> impl Iterator<Item = Rect> + '_ {
  report
    .segments
    .iter()
    .filter(move |segment| segment.dy() == dy)
    .map(|segment| Rect {
      x: segment.x,
      y: segment.head_y,
      width: segment.width,
      height: segment.height,
    })
}

/// Columns `x0..x1` a rect covers, when it covers row `y`.
fn columns_at(rect: &Rect, y: usize) -> Option<(usize, usize)> {
  let rows = rect.y as usize..(rect.y + rect.height) as usize;
  rows
    .contains(&y)
    .then_some((rect.x as usize, (rect.x + rect.width) as usize))
}

/// Whether `rows` rows of the base image from `base` may face as many of
/// the head image from `head`: each pixel of a row that faces another row
/// than its own is content that moved by that distance, a change the report
/// holds, or the same within the mask's threshold.
fn faces(input: &Input, report: &ShiftReport, base: usize, head: usize, rows: usize) -> bool {
  if base == head {
    return true;
  }
  let dy = head as i64 - base as i64;
  // The areas that need no checking, among which few reach these rows.
  let near =
    |rect: &Rect, y: usize| (rect.y as usize) < y + rows && (rect.y + rect.height) as usize > y;
  let moved: Vec<Rect> = moved(report, dy).filter(|rect| near(rect, head)).collect();
  let inserted: Vec<&Rect> = report
    .inserted
    .iter()
    .filter(|rect| near(rect, head))
    .collect();
  let removed: Vec<&Rect> = report
    .removed
    .iter()
    .filter(|rect| near(rect, base))
    .collect();
  let mut explained: Vec<(usize, usize)> = Vec::new();
  for (base_y, head_y) in (base..base + rows).zip(head..head + rows) {
    explained.clear();
    explained.extend(moved.iter().filter_map(|rect| columns_at(rect, head_y)));
    explained.extend(inserted.iter().filter_map(|rect| columns_at(rect, head_y)));
    explained.extend(removed.iter().filter_map(|rect| columns_at(rect, base_y)));
    explained.sort_unstable();
    let same = |x0: usize, x1: usize| {
      x0 >= x1
        || matches(
          input.head.row(head_y, x0, x1 - 1),
          input.base.row(base_y, x0, x1 - 1),
          input.max_delta,
          |_, _| false,
        )
    };
    let mut x = 0;
    for &(start, end) in &explained {
      if !same(x, start) {
        return false;
      }
      x = x.max(end);
    }
    if !same(x, input.base.width) {
      return false;
    }
  }
  true
}

/// Clear columns `x0..x1` of the packed rows `bits`.
pub(crate) fn clear(bits: &mut [u8], stride: usize, (x0, x1): (usize, usize)) {
  if x0 >= x1 {
    return;
  }
  // The bits to keep in the first and in the last byte the columns reach.
  let (first, last) = (x0 / 8, (x1 - 1) / 8);
  let before = !(0xffu8 >> (x0 % 8));
  let after = if x1 % 8 == 0 { 0 } else { 0xffu8 >> (x1 % 8) };
  for row in bits.chunks_mut(stride) {
    if first == last {
      row[first] &= before | after;
      continue;
    }
    row[first] &= before;
    row[first + 1..last].fill(0);
    row[last] &= after;
  }
}

/// The two images from the rows a piece pairs, and the row of those views
/// the piece starts at: the rows the detectors of rendering noise read
/// above and below the piece are kept, as many as both images have, for
/// them to read the same neighbours they read in the first scan. The
/// classic detector looks at the neighbours of a neighbour, two rows away.
fn windows<'a>(
  input: &Input<'a>,
  (base, head): (usize, usize),
  rows: usize,
) -> (View<'a>, View<'a>, usize) {
  let above = base.min(head).min(WINDOW);
  let (base, head) = (
    input.base.skip_rows(base - above),
    input.head.skip_rows(head - above),
  );
  // Both on one canvas: the detectors read the same neighbours in each.
  let height = (above + rows + WINDOW).min(base.height).min(head.height);
  (base.crop(height), head.crop(height), above)
}

/// The mask of the rows as `pieces` pair them.
fn mask(input: &Input, report: &ShiftReport, pieces: &[Piece], height: usize) -> Mask {
  let width = input.base.width;
  let stride = width.div_ceil(8);
  let mut bits = vec![0u8; stride * height];
  let rows_of = |piece: &Piece| piece.y * stride..(piece.y + piece.rows) * stride;
  // An image that has no rows for a piece is transparent there.
  for piece in pieces {
    let plane = &mut bits[rows_of(piece)];
    match piece.pair() {
      // Rows that face their own are in the mask already.
      Some((base, head)) if base == head => {
        for (row, y) in plane.chunks_mut(stride).zip(base..) {
          row.copy_from_slice(input.mask.row(y));
        }
      }
      Some(pair) => {
        let (base, head, first_row) = windows(input, pair, piece.rows);
        scan_plane(base, head, first_row, plane, input.max_delta, input.noise);
      }
      // Rows facing a blank have nothing to differ from.
      None => {}
    }
  }

  // What is only movement is no change: the blocks that moved by the
  // distance their rows are paired at, which rendering them anew a fraction
  // of a pixel away leaves traces of, and what the report hides of rows
  // that face their own.
  for piece in pieces {
    let Some((base, head)) = piece.pair() else {
      continue;
    };
    let dy = head as i64 - base as i64;
    let hidden = report.hidden.iter().copied().filter(|_| dy == 0);
    for rect in moved(report, dy).chain(hidden) {
      let start = (rect.y as usize).max(head);
      let end = ((rect.y + rect.height) as usize).min(head + piece.rows);
      if start < end {
        let rows = (piece.y + start - head) * stride..(piece.y + end - head) * stride;
        let columns = (rect.x as usize, ((rect.x + rect.width) as usize).min(width));
        clear(&mut bits[rows], stride, columns);
      }
    }
  }
  Mask::from_rows(width as u32, height as u32, bits)
}

/// The rows of one image in `pieces`, consecutive ones as one run.
fn runs(pieces: &[Piece], source: impl Fn(&Piece) -> Option<usize>) -> Vec<AlignedRows> {
  let mut runs: Vec<AlignedRows> = Vec::new();
  for piece in pieces {
    let Some(source_y) = source(piece) else {
      continue;
    };
    let (source_y, y, height) = (source_y as u32, piece.y as u32, piece.rows as u32);
    match runs.last_mut() {
      Some(last) if last.source_y + last.height == source_y && last.y + last.height == y => {
        last.height += height;
      }
      _ => runs.push(AlignedRows {
        source_y,
        y,
        height,
      }),
    }
  }
  runs
}

/// Line up the two images of `report`, when cutting them across their whole
/// width lines up everything that moved.
pub(crate) fn align(input: &Input, report: &ShiftReport) -> Option<Alignment> {
  let (_, base_rows) = input.base.image_size();
  let (_, head_rows) = input.head.image_size();
  let pieces = pieces(report, base_rows, head_rows, |base, head, rows| {
    faces(input, report, base, head, rows)
  })?;
  let height = pieces.last().map_or(0, |piece| piece.y + piece.rows);
  Some(Alignment {
    height: height as u32,
    base: runs(&pieces, |piece| piece.base),
    head: runs(&pieces, |piece| piece.head),
    mask: mask(input, report, &pieces, height),
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::antialias::Noise;
  use crate::image::Image;
  use crate::options::Antialiasing;
  use crate::shift::ShiftSegment;

  fn segment(base_y: u32, head_y: u32, height: u32) -> ShiftSegment {
    ShiftSegment {
      x: 0,
      width: 200,
      base_y,
      head_y,
      height,
      dx: 0,
    }
  }

  fn band(y: u32, height: u32) -> Rect {
    Rect {
      x: 0,
      y,
      width: 200,
      height,
    }
  }

  fn report(segments: &[ShiftSegment], inserted: &[Rect], removed: &[Rect]) -> ShiftReport {
    ShiftReport {
      segments: segments.to_vec(),
      inserted: inserted.to_vec(),
      removed: removed.to_vec(),
      ..ShiftReport::default()
    }
  }

  /// The rows of each image, as `(source_y, y, height)`, when every pair of
  /// rows may face each other.
  fn cut(report: &ShiftReport, base_rows: usize, head_rows: usize) -> Option<[Vec<[u32; 3]>; 2]> {
    cut_where(report, base_rows, head_rows, |_, _| true)
  }

  /// The same, when base row `base` may face head row `head` only where
  /// `faces(base, head)` says so.
  fn cut_where(
    report: &ShiftReport,
    base_rows: usize,
    head_rows: usize,
    faces: impl Fn(usize, usize) -> bool,
  ) -> Option<[Vec<[u32; 3]>; 2]> {
    let pieces = pieces(report, base_rows, head_rows, |base, head, rows| {
      (0..rows).all(|row| base == head || faces(base + row, head + row))
    })?;
    let rows = |runs: Vec<AlignedRows>| {
      runs
        .into_iter()
        .map(|run| [run.source_y, run.y, run.height])
        .collect()
    };
    Some([
      rows(runs(&pieces, |piece| piece.base)),
      rows(runs(&pieces, |piece| piece.head)),
    ])
  }

  #[test]
  fn leaves_the_base_blank_where_the_head_has_new_rows() {
    let report = report(&[segment(90, 120, 310)], &[band(90, 30)], &[]);
    assert_eq!(
      cut(&report, 400, 430),
      Some([vec![[0, 0, 90], [90, 120, 310]], vec![[0, 0, 430]]])
    );
  }

  #[test]
  fn leaves_the_head_blank_where_rows_of_the_base_are_gone() {
    let report = report(&[segment(120, 90, 310)], &[], &[band(90, 30)]);
    assert_eq!(
      cut(&report, 430, 400),
      Some([vec![[0, 0, 430]], vec![[0, 0, 90], [90, 120, 310]]])
    );
  }

  #[test]
  fn puts_the_blank_in_front_of_the_new_rows() {
    // The new rows start at 62: the report holds their content, not the 8
    // rows of background between it and the block.
    let report = report(&[segment(70, 100, 330)], &[band(62, 20)], &[]);
    assert_eq!(
      cut(&report, 400, 430),
      Some([vec![[0, 0, 62], [62, 92, 338]], vec![[0, 0, 430]]])
    );
  }

  #[test]
  fn comes_back_level_after_rows_added_then_removed() {
    let report = report(&[segment(90, 120, 180)], &[band(90, 30)], &[band(270, 30)]);
    assert_eq!(
      cut(&report, 400, 400),
      Some([
        vec![[0, 0, 90], [90, 120, 310]],
        vec![[0, 0, 300], [300, 330, 100]]
      ])
    );
  }

  #[test]
  fn pairs_replaced_content_from_the_top() {
    let report = report(
      &[segment(160, 200, 240)],
      &[band(100, 100)],
      &[band(100, 60)],
    );
    assert_eq!(
      cut(&report, 400, 440),
      Some([vec![[0, 0, 160], [160, 200, 240]], vec![[0, 0, 440]]])
    );
  }

  #[test]
  fn reads_blocks_a_row_apart_as_one_run() {
    let report = report(
      &[segment(90, 120, 100), segment(191, 221, 209)],
      &[band(90, 30), band(220, 1)],
      &[],
    );
    assert_eq!(
      cut(&report, 400, 430),
      Some([vec![[0, 0, 90], [90, 120, 310]], vec![[0, 0, 430]]])
    );
  }

  #[test]
  fn reads_columns_pushed_by_the_same_amount_as_one_block() {
    let right = ShiftSegment {
      x: 100,
      width: 100,
      ..segment(150, 180, 100)
    };
    let report = report(&[segment(90, 120, 310), right], &[band(90, 30)], &[]);
    assert_eq!(
      cut(&report, 400, 430),
      Some([vec![[0, 0, 90], [90, 120, 310]], vec![[0, 0, 430]]])
    );
  }

  #[test]
  fn cuts_nothing_when_no_cut_lines_the_blocks_up() {
    // Two columns pushed by different amounts.
    let right = ShiftSegment {
      x: 100,
      width: 100,
      ..segment(90, 190, 250)
    };
    let columns = report(&[segment(90, 120, 300), right], &[], &[]);
    assert_eq!(cut(&columns, 400, 440), None);
    // Two blocks that swapped.
    let swapped = report(&[segment(200, 100, 100), segment(100, 200, 100)], &[], &[]);
    assert_eq!(cut(&swapped, 400, 400), None);
    // A block that crosses another.
    let crossed = report(&[segment(300, 100, 40), segment(200, 230, 200)], &[], &[]);
    assert_eq!(cut(&crossed, 400, 430), None);
  }

  #[test]
  fn cuts_nothing_when_content_only_moved_sideways() {
    let sideways = ShiftSegment {
      dx: 8,
      ..segment(90, 90, 100)
    };
    assert_eq!(cut(&report(&[sideways], &[], &[]), 400, 400), None);
    // Nor when the head image is taller for another reason.
    assert_eq!(cut(&report(&[sideways], &[], &[]), 400, 420), None);
  }

  #[test]
  fn keeps_rows_that_carry_on_in_one_piece() {
    // Two blocks ten rows apart, pushed by the same banner: the rows between
    // them are paired at the same distance, and scanned with them.
    let report = report(
      &[segment(90, 120, 100), segment(200, 230, 200)],
      &[band(90, 30)],
      &[],
    );
    let pieces = pieces(&report, 400, 430, |_, _, _| true).expect("pieces");
    let piece = |y, base, head, rows| Piece {
      y,
      base,
      head,
      rows,
    };
    assert_eq!(
      pieces,
      [
        piece(0, Some(0), Some(0), 90),
        piece(90, None, Some(90), 30),
        piece(120, Some(90), Some(120), 310),
      ]
    );
  }

  #[test]
  fn moves_the_blank_down_to_where_the_rows_below_it_line_up() {
    // A card in a row of cards grows from row 20, and the section below
    // moves down 30 rows. The cards beside it did not move: their rows
    // above row 60 only face their own, and the blank can only go below.
    let report = report(&[segment(100, 130, 300)], &[band(20, 30)], &[]);
    let faces = |base: usize, head: usize| head == base + 30 && base >= 60;
    assert_eq!(
      cut_where(&report, 400, 430, faces),
      Some([vec![[0, 0, 60], [60, 90, 340]], vec![[0, 0, 430]]])
    );
  }

  #[test]
  fn moves_the_blank_up_to_where_the_rows_above_it_line_up() {
    // Content laid out a fraction of a row lower lands partly 30 and partly
    // 31 rows down. The last row of the gap belongs with the block below,
    // which moved 31: the blank goes above it.
    let report = report(&[segment(0, 30, 100), segment(105, 136, 295)], &[], &[]);
    let faces = |base: usize, head: usize| head == base + 31 || (head == base + 30 && base < 104);
    assert_eq!(
      cut_where(&report, 400, 431, faces),
      Some([vec![[0, 30, 104], [104, 135, 296]], vec![[0, 0, 431]]])
    );
  }

  #[test]
  fn cuts_nothing_when_no_blank_lines_the_rows_up() {
    let report = report(&[segment(0, 30, 100), segment(110, 170, 290)], &[], &[]);
    assert_eq!(cut_where(&report, 400, 460, |_, _| false), None);
  }

  #[test]
  fn counts_blocks_that_also_moved_sideways_as_moved() {
    let sideways = ShiftSegment {
      dx: 8,
      ..segment(150, 180, 40)
    };
    let report = report(&[segment(90, 120, 60), sideways], &[], &[]);
    let rects: Vec<Rect> = moved(&report, 30).collect();
    assert_eq!(rects, [band(120, 60), band(180, 40)]);
    assert_eq!(moved(&report, 0).count(), 0);
  }

  #[test]
  fn scans_a_piece_with_the_rows_the_detectors_read_around_it() {
    // Pixels numbered row by row, four to a row.
    let image = Image::new(4, 20, (0..80).collect()).unwrap();
    let view = View::new(&image, 4, 20);
    let mask = Mask::from_fn(4, 20, |_, _| false);
    let input = Input {
      base: view,
      head: view,
      raw_rows: (0, 19),
      raw_columns: &[0],
      mask: &mask,
      max_delta: 0,
      edge_delta: 0,
      noise: Noise::new(Antialiasing::Classic, 0),
      min_rows: 4,
    };
    // Base rows 5..9 face head rows 8..12: three rows of each are kept
    // above them, and three below.
    let (base, head, first_row) = windows(&input, (5, 8), 4);
    assert_eq!(first_row, 3);
    assert_eq!((base.height, head.height), (10, 10));
    assert_eq!((base.at(0, 0), head.at(0, 0)), (8, 20));
    // Near the top and the bottom, as many as both images have.
    let (base, _, first_row) = windows(&input, (1, 8), 4);
    assert_eq!((first_row, base.at(0, 0)), (1, 0));
    let (base, head, _) = windows(&input, (5, 14), 4);
    assert_eq!((base.height, head.height), (3 + 4 + 2, 3 + 4 + 2));
  }

  #[test]
  fn clears_columns_of_packed_rows() {
    let mut bits = vec![0xffu8; 4];
    clear(&mut bits, 2, (3, 10));
    assert_eq!(bits, [0b1110_0000, 0b0011_1111, 0b1110_0000, 0b0011_1111]);

    // Within one byte, up to a byte boundary, and across whole bytes.
    let cleared = |x0, x1| {
      let mut bits = vec![0xffu8; 4];
      clear(&mut bits, 4, (x0, x1));
      bits
    };
    assert_eq!(cleared(2, 5), [0b1100_0111, 0xff, 0xff, 0xff]);
    assert_eq!(cleared(4, 8), [0b1111_0000, 0xff, 0xff, 0xff]);
    assert_eq!(cleared(0, 32), [0, 0, 0, 0]);
    assert_eq!(cleared(7, 25), [0b1111_1110, 0, 0, 0b0111_1111]);
    assert_eq!(cleared(9, 9), [0xff; 4]);
  }
}
