//! Telling which words of a text changed.
//!
//! Change one word of a paragraph and every word after it moves, some of them
//! to the next line: the mask marks the rest of the paragraph, the old text
//! and the new one over each other, and nobody can read either. This module
//! compares the two images word by word instead, the way a text diff does, and
//! reports the words that are gone and those that are new.
//!
//! Nothing here reads text. A word is ink between two gaps, and two words are
//! the same when moving the ink of one by less than a pixel gives the other. It
//! goes like this:
//!
//! 1. What is left of the mask once movement is set aside is grouped into
//!    blocks, near enough to be the lines of one paragraph.
//! 2. In each image, the block is cut into lines, at the rows without ink, and
//!    each line into words, at the gaps wider than those between letters. The
//!    background is the colour most of the block has: without one, the block
//!    is a picture, not text. Underlines are set aside, for they join words,
//!    and told with the words they are under.
//! 3. The words of the two images are matched in reading order, keeping as
//!    many as can be. What is left on one side is gone, on the other new, and
//!    so is a word now higher or lower than the rest of its line.
//!
//! A block is only reported when one of its words changed, and only the lines
//! its words are on are taken out of the mask. A background of another colour,
//! a border, a photo, text that moved without a word of it changing: the mask
//! shows those better, and keeps doing so.

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use crate::delta::{max_delta, within};
use crate::mask::{Mask, Rect};
use crate::shift::{Input, ShiftReport};
use crate::view::View;

/// Side of the cells the mask is grouped by: as many columns as a byte of it.
const CELL: usize = 8;
/// Cells without a difference between two that still belong to one block:
/// the lines of a paragraph are further apart than its words.
const BLOCK_GAP: usize = 3;
/// Widest gap between two lines of one text.
const MAX_LINE_GAP: usize = 64;
/// Tallest text made of several blocks, in pixels and in times the height of
/// one of them: the lines of large letters are blocks of their own. Past both,
/// they are a page rather than a text, which is cut where its blocks are the
/// furthest apart.
const MAX_TEXT: (usize, usize) = (800, 32);
/// Most pixels of the two images to read as text, all blocks together and with
/// what is around them: what a page redrawn from top to bottom may cost. The
/// mask shows the rest.
const MAX_READ: usize = 16_000_000;
/// How far around a block the words it cuts through are followed at first,
/// across and down: this many times its height, or that of the blocks a text
/// is made of, within bounds.
const MARGIN: (usize, usize) = (4, 1);
const LEAST_MARGIN: (usize, usize) = (64, 24);
/// How far they are when one of them goes on past that.
const MOST_MARGIN: (usize, usize) = (320, MAX_LINE / 2);
/// Colours past which a block is a picture.
const MAX_COLORS: usize = 20_000;
/// Colour distance, on the scale of a tier, from which a pixel is ink.
const INK: f64 = 0.07;
/// Share of the strongest ink of a block under which a pixel is no letter: a
/// light border around dark text.
const FAINT: f32 = 0.15;
/// Share of a block its background covers, at least.
const BACKGROUND_SHARE: f64 = 0.5;
/// Length from which a run of one colour is a rule rather than a letter: an
/// underline, the border of a table or of a card.
const RULE_WIDTH: usize = 64;
const RULE_HEIGHT: usize = 32;
/// How many times taller than wide a rule down the page is: a stem is
/// thicker for its height.
const RULE_SLENDER: usize = 12;
/// Width from which an empty strip between two blocks parts two columns, when
/// it is no less than the lines are tall: a wide space is narrower.
const GUTTER: usize = 24;
/// Most rows with nothing on them within a line of text, or a rule: between
/// two lines there are more.
const ROWS_APART: usize = 3;
/// Tallest line of text.
const MAX_LINE: usize = 220;
/// How many times taller than wide what stands at either end of a label is,
/// when it is the side of a button.
const BAR: usize = 4;
/// Height under which a line is a speck, as a share of that of the others.
const SPECK: f32 = 0.5;
/// Gap between two words as a share of the height of their line: where the
/// cut is looked for, and where it is when the gaps do not tell.
const WORD_GAP: (f32, f32) = (0.12, 0.3);
const DEFAULT_WORD_GAP: f32 = 0.2;
/// How much wider the gaps between words are than those within, at least.
const WORD_GAP_STEP: f32 = 0.06;
/// Ink a word may have that the other lacks a pixel around it, in pixels of
/// solid ink, for the two to be the same drawn at different fractions of a
/// pixel: a browser does not draw a stem quite as dark across two pixels. So
/// much for small text, and more for larger, whose strokes are thicker, as a
/// share of the height of the word.
const SAME_WORD: (f32, f32) = (0.35, 0.8);
const SAME_WORD_BY_ROW: f32 = 0.03;
/// Columns this is looked at over, at most.
const STROKE: usize = 3;
/// How far a channel of a pixel may be from the colour of its word, which the
/// others then tell enough of.
const SHADE: i64 = 12;
/// Shortest run of one colour an underline is made of, and how long one of
/// them is at least, within a line and under it, as shares of its height.
const UNDERLINE_PIECE: (usize, f32) = (4, 0.2);
const UNDERLINE: (f32, f32) = (1.5, 0.5);
/// Widest gap a letter leaves in it.
const UNDERLINE_SKIP: f32 = 0.6;
/// How far under a line its underline is, and how thick at most.
const UNDERLINE_BELOW: f32 = 0.35;
const UNDERLINE_THICK: f32 = 0.25;
/// Where a line is struck through rather than underlined, above that share
/// of its height.
const STRUCK: f32 = 0.75;
/// Share of its own ink an underline may differ by, and levels of a channel it
/// takes at least: a pale one is an underline too.
const SAME_UNDERLINE: (f32, f32) = (0.2, 4.0);
/// Share of its ink a word may gain or lose, rendered anew: more is another
/// colour, or another weight.
const SAME_INK: f32 = 0.1;
/// The same for a word drawn at the same fraction of a pixel, and how far its
/// pixels may be from those of the other once of one colour, as a share of its
/// solid ink, for that to be so.
const SAME_COLOR: f32 = 0.03;
const SAME_SHAPE: f32 = 0.18;
/// Columns around a word that rendering it anew may reach.
const FRINGE: usize = 2;
/// Most pairs of words to compare, all blocks together.
const MAX_PAIRS: usize = 250_000;
/// Share of the differing pixels of a block that words may leave out: past
/// it, the block is something else with a word or two in it.
const UNEXPLAINED: f64 = 0.5;

/// A text of which some words changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordChange {
  /// Where the mask marks this text, line by line: leave these areas out of
  /// it and mark the words instead. A line is in several where something that
  /// is no word differs between two of them, which the mask is left to show. In the mask of the alignment when there
  /// is one, in the comparison's otherwise. No two of them overlap, in this
  /// change or between changes.
  pub hidden: Vec<Rect>,
  /// Words of the base image the head image no longer has.
  pub removed: Vec<Rect>,
  /// Words of the head image the base image did not have.
  pub added: Vec<Rect>,
  /// Where `removed` words were in the head image, when none took their
  /// place: the space between the words now on either side of it, or the one
  /// next to the first of them when they are columns apart, or to the only of
  /// them on its line.
  pub cut: Vec<Rect>,
}

/// Where each row of the mask comes from in an image, `None` when the image
/// is blank there.
struct Rows(Vec<Option<usize>>);

impl Rows {
  /// The rows of the image among rows `start..end` of the mask.
  fn sources(&self, start: usize, end: usize) -> Option<(usize, usize)> {
    let mut rows = self.0[start..end.min(self.0.len())].iter().flatten();
    let first = *rows.next()?;
    Some((first, rows.next_back().copied().unwrap_or(first) + 1))
  }
}

/// The mask a diff is read on, and where its rows come from in each image.
struct Page<'a> {
  /// With movement left out.
  mask: Cow<'a, Mask>,
  base: Rows,
  head: Rows,
}

/// Columns and rows, the ends left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Area {
  x0: usize,
  x1: usize,
  y0: usize,
  y1: usize,
}

impl Area {
  fn of(rect: &Rect) -> Self {
    Area {
      x0: rect.x as usize,
      x1: (rect.x + rect.width) as usize,
      y0: rect.y as usize,
      y1: (rect.y + rect.height) as usize,
    }
  }

  fn rect(&self) -> Rect {
    Rect {
      x: self.x0 as u32,
      y: self.y0 as u32,
      width: (self.x1 - self.x0) as u32,
      height: (self.y1 - self.y0) as u32,
    }
  }

  fn union(&self, other: &Area) -> Area {
    Area {
      x0: self.x0.min(other.x0),
      x1: self.x1.max(other.x1),
      y0: self.y0.min(other.y0),
      y1: self.y1.max(other.y1),
    }
  }

  fn overlaps(&self, other: &Area) -> bool {
    self.x0 < other.x1 && other.x0 < self.x1 && self.y0 < other.y1 && other.y0 < self.y1
  }
}

fn holds(rect: &Rect, x: usize, y: usize) -> bool {
  (rect.x as usize..(rect.x + rect.width) as usize).contains(&x)
    && (rect.y as usize..(rect.y + rect.height) as usize).contains(&y)
}

impl Page<'_> {
  /// How many columns of `x0..x1` differ in row `y`.
  fn count(&self, y: usize, x0: usize, x1: usize) -> u64 {
    if x0 < x1 {
      self.mask.count_in_row(y, x0, x1 - 1)
    } else {
      0
    }
  }

  /// Whether a block has something to show on all of its rows, give or take
  /// [`ROWS_APART`] of them: a line of text, or a rule.
  fn is_solid(&self, base: View, head: View, block: &Area) -> bool {
    let is_plain = |view: View, y: usize| {
      let row = view.row(y, block.x0, block.x1 - 1).pixels;
      row.iter().all(|&pixel| pixel == row[0])
    };
    let (mut seen, mut plain) = (false, 0);
    for y in block.y0..block.y1 {
      let nothing = match (self.base.0[y], self.head.0[y]) {
        (Some(_), Some(_)) => self.count(y, block.x0, block.x1) == 0,
        (Some(y), None) => is_plain(base, y),
        (None, Some(y)) => is_plain(head, y),
        (None, None) => true,
      };
      if nothing {
        plain += 1;
      } else if seen && plain > ROWS_APART {
        return false;
      } else {
        (seen, plain) = (true, 0);
      }
    }
    true
  }

  /// Whether an empty strip runs between two blocks, down the rows of both:
  /// what is on either side of it is in columns of its own. Between the end
  /// of a line and the start of the next one, there is text.
  fn is_gutter(&self, base: View, head: View, a: &Area, b: &Area) -> bool {
    // Blocks are made of cells, and reach a little past what they hold.
    let x0 = a.x1.min(b.x1).saturating_sub(CELL);
    let x1 = (a.x0.max(b.x0) + CELL).min(self.mask.width() as usize);
    let wide = (a.y1 - a.y0).min(b.y1 - b.y0).min(GUTTER);
    if x1 < x0 + wide {
      return false;
    }
    let rows = a.y0.min(b.y0)..a.y1.max(b.y1);
    [(base, &self.base), (head, &self.head)]
      .into_iter()
      .all(|(view, sources)| {
        let mut first: Option<&[u32]> = None;
        let mut plain = vec![true; x1 - x0];
        for y in sources.0[rows.clone()].iter().flatten() {
          let row = view.row(*y, x0, x1 - 1).pixels;
          let first = first.get_or_insert(row);
          for (plain, (a, b)) in plain.iter_mut().zip(row.iter().zip(first.iter())) {
            *plain &= a == b;
          }
        }
        let columns: Vec<Option<u32>> = plain
          .iter()
          .enumerate()
          .map(|(x, plain)| plain.then(|| first.and_then(|row| row.get(x).copied()).unwrap_or(0)))
          .collect();
        columns
          .chunk_by(|a, b| a == b)
          .any(|strip| strip[0].is_some() && strip.len() >= wide)
      })
  }

  /// Whether one of two blocks is in a box the other is out of: the side of a
  /// card, or where its background ends, runs down between them. Two cards
  /// may be too close for a gutter, with their borders across what there is.
  fn is_boxed(&self, base: View, head: View, a: &Area, b: &Area) -> bool {
    let x0 = a.x1.min(b.x1).saturating_sub(CELL);
    let x1 = (a.x0.max(b.x0) + CELL).min(self.mask.width() as usize);
    if x1 < x0 + 2 * CELL {
      return false;
    }
    let most = max_delta(0.02);
    let has_side = |block: &Area| {
      // Blocks are made of cells, and a rounded corner may start right under
      // the last line.
      let differs = |y: &usize| match (self.base.0[*y], self.head.0[*y]) {
        (Some(_), Some(_)) => self.count(*y, block.x0, block.x1) > 0,
        _ => true,
      };
      let mut rows = block.y0..block.y1;
      let Some(first) = rows.find(differs) else {
        return false;
      };
      let last = rows.rfind(differs).unwrap_or(first);
      // No letter is as tall as several lines, but one may be taller than
      // what differs on its own.
      let height = last + 1 - first;
      let one_line = self.is_solid(base, head, block);
      let least = RULE_HEIGHT.max(if one_line { 2 * height } else { height });
      let middle = (first + last) / 2;
      [(base, &self.base), (head, &self.head)]
        .into_iter()
        .all(|(view, sources)| {
          let pixels = |y: usize| Some(view.row(sources.0[y]?, x0, x1 - 1).pixels);
          let Some(colors) = pixels(middle) else {
            return false;
          };
          (1..colors.len()).any(|x| {
            let side = &colors[x - 1..=x];
            let goes_on = |y: &usize| pixels(*y).is_none_or(|row| row[x - 1..=x] == *side);
            if within(side[0], side[1], most) {
              return false;
            }
            let above = (0..middle).rev().take_while(goes_on).take(least).count();
            let below = (middle..sources.0.len()).take_while(goes_on);
            let below = below.take(least).count();
            middle - above <= first && middle + below > last && above + below >= least
          })
        })
    };
    has_side(a) || has_side(b)
  }

  /// Cut out of `lines` what differs between their words without being one of
  /// them, in `read`: a bar, letters too faint to be told from a border. The
  /// mask is all there is to show it.
  fn without_unread(&self, lines: &[Area], read: &[Area]) -> Vec<Area> {
    let mut left = Vec::with_capacity(lines.len());
    for line in lines {
      let mut words: Vec<&Area> = read.iter().filter(|word| word.overlaps(line)).collect();
      words.sort_unstable_by_key(|word| word.x0);
      let (mut x0, mut end) = (line.x0, line.x0);
      for word in words {
        if word.x0 > end && (line.y0..line.y1).any(|y| self.count(y, end, word.x0) > 0) {
          left.push(Area {
            x0,
            x1: end,
            ..*line
          });
          x0 = word.x0;
        }
        end = end.max(word.x1).min(line.x1);
      }
      left.push(Area { x0, ..*line });
    }
    left.retain(|line| line.x0 < line.x1);
    left
  }

  /// Group what differs into blocks: cells of the mask no further apart
  /// than the lines of a text are.
  fn blocks(&self, base: View, head: View) -> Vec<Area> {
    let (width, height) = (self.mask.width() as usize, self.mask.height() as usize);
    let (columns, rows) = (width.div_ceil(CELL), height.div_ceil(CELL));
    let mut cells = vec![false; columns * rows];
    for y in 0..height {
      let row = &mut cells[y / CELL * columns..][..columns];
      match (self.base.0[y], self.head.0[y]) {
        (Some(_), Some(_)) => {
          // A byte of the mask is a cell wide.
          for (cell, &byte) in row.iter_mut().zip(self.mask.row(y)) {
            *cell |= byte != 0;
          }
        }
        // Rows facing a blank are in no mask, and are new or gone: what
        // they hold besides background belongs with the changes around it.
        (Some(y), None) => ink_cells(base, y, row),
        (None, Some(y)) => ink_cells(head, y, row),
        (None, None) => {}
      }
    }

    let mut blocks: Vec<Area> = Vec::new();
    let mut stack = Vec::new();
    for start in 0..cells.len() {
      if !std::mem::take(&mut cells[start]) {
        continue;
      }
      let (mut x0, mut x1, mut y0, mut y1) = (columns, 0, rows, 0);
      stack.push(start);
      while let Some(cell) = stack.pop() {
        let (x, y) = (cell % columns, cell / columns);
        (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
        for ny in y.saturating_sub(BLOCK_GAP)..(y + BLOCK_GAP + 1).min(rows) {
          for nx in x.saturating_sub(BLOCK_GAP)..(x + BLOCK_GAP + 1).min(columns) {
            if std::mem::take(&mut cells[ny * columns + nx]) {
              stack.push(ny * columns + nx);
            }
          }
        }
      }
      blocks.push(Area {
        x0: x0 * CELL,
        x1: ((x1 + 1) * CELL).min(width),
        y0: y0 * CELL,
        y1: ((y1 + 1) * CELL).min(height),
      });
    }
    merge_overlapping(blocks)
  }
}

/// Group blocks one above the other that may be lines of one text: the larger
/// its letters, the further apart its lines. Those side by side are one text
/// when each is one line, as the items of a menu are: with more of them, they
/// are columns, and so are those with a gutter or the side of a box between
/// them.
fn paragraphs(
  blocks: Vec<Area>,
  is_one_line: impl Fn(&Area) -> bool,
  is_apart: impl Fn(&Area, &Area) -> bool,
) -> Vec<Vec<Area>> {
  let height = |area: &Area| area.y1 - area.y0;
  let follows = |above: &Area, below: &Area| {
    let most = height(above).min(height(below)).min(MAX_LINE_GAP);
    let across = above
      .x0
      .max(below.x0)
      .saturating_sub(above.x1.min(below.x1));
    if across >= 2 * MAX_LINE_GAP {
      return false;
    }
    let under = below.y0 + CELL >= above.y1 && below.y0.saturating_sub(above.y1) <= most;
    let beside = (above.y0, above.y1) == (below.y0, below.y1) && height(above) <= MAX_LINE_GAP;
    under && !is_apart(above, below) || beside && is_one_line(above) && is_one_line(below)
  };
  let mut paragraphs: Vec<Vec<Area>> = Vec::new();
  // Those the next block may still follow, blocks being top to bottom: where
  // each ends.
  let mut open: Vec<(usize, usize)> = Vec::new();
  for block in blocks {
    open.retain(|&(_, end)| end + MAX_LINE_GAP >= block.y0);
    let found = open.iter_mut().find(|&&mut (index, _)| {
      let mut above = paragraphs[index].iter().rev();
      above.any(|above| follows(above, &block))
    });
    match found {
      Some((index, end)) => {
        *end = block.y1.max(*end);
        paragraphs[*index].push(block);
      }
      None => {
        open.push((paragraphs.len(), block.y1));
        paragraphs.push(vec![block]);
      }
    }
  }
  paragraphs
}

/// Cut the blocks of one text where they are the furthest apart, until none is
/// taller than a text is.
fn cut_tall(blocks: Vec<Area>) -> Vec<Vec<Area>> {
  let (top, bottom) = blocks.iter().fold((usize::MAX, 0), |(top, bottom), block| {
    (top.min(block.y0), bottom.max(block.y1))
  });
  let most = MAX_TEXT
    .0
    .max(MAX_TEXT.1 * usual_height(&blocks).min(MAX_LINE_GAP));
  if blocks.len() == 1 || bottom - top <= most {
    return vec![blocks];
  }
  // Blocks are top to bottom. Between gaps alike, near the middle.
  let mut end = blocks[0].y1;
  let mut widest = (0, 0, 0);
  for (index, block) in blocks.iter().enumerate().skip(1) {
    let gap = block.y0.saturating_sub(end);
    widest = widest.max((gap, index.min(blocks.len() - index), index));
    end = end.max(block.y1);
  }
  let (above, below) = blocks.split_at(widest.2);
  [cut_tall(above.to_vec()), cut_tall(below.to_vec())].concat()
}

/// Mark the cells where row `y` of `view` is not plain.
fn ink_cells(view: View, y: usize, cells: &mut [bool]) {
  let row = view.row(y, 0, view.width - 1);
  let mut before = row.pixels.first().copied().unwrap_or(0);
  for (cell, pixels) in cells.iter_mut().zip(row.pixels.chunks(CELL)) {
    // No early exit: that is what lets it compare several at once.
    let plain = pixels
      .iter()
      .fold(true, |plain, &pixel| plain & (pixel == before));
    *cell |= !plain;
    before = pixels[pixels.len() - 1];
  }
  // The edge of an image narrower than the canvas.
  if row.zeros > 0 && before != 0 {
    cells[row.pixels.len() / CELL] = true;
  }
}

/// Merge the areas that overlap, and sort them top to bottom.
fn merge_overlapping(mut areas: Vec<Area>) -> Vec<Area> {
  loop {
    areas.sort_unstable_by_key(|area| (area.y0, area.x0));
    let count = areas.len();
    let mut merged: Vec<Area> = Vec::with_capacity(count);
    // Those that reach the row the next area starts at.
    let mut open: Vec<usize> = Vec::new();
    for area in areas {
      open.retain(|&index| merged[index].y1 > area.y0);
      match open.iter().find(|&&index| merged[index].overlaps(&area)) {
        Some(&index) => merged[index] = merged[index].union(&area),
        None => {
          open.push(merged.len());
          merged.push(area);
        }
      }
    }
    // Once larger, one may reach areas it was clear of.
    if merged.len() == count {
      return merged;
    }
    areas = merged;
  }
}

/// Hashes a colour: the default hasher is made to resist crafted keys, and
/// takes most of the time it takes to count them.
#[derive(Default)]
struct ColorHasher(u64);

impl Hasher for ColorHasher {
  fn finish(&self) -> u64 {
    self.0
  }

  fn write(&mut self, bytes: &[u8]) {
    for &byte in bytes {
      self.write_u32(byte.into());
    }
  }

  fn write_u32(&mut self, color: u32) {
    let mixed = (self.0 ^ u64::from(color)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    self.0 = mixed ^ (mixed >> 32);
  }
}

/// The colour most of a block has, or a shade of it, when one does.
fn background(view: View, block: Area) -> Option<u32> {
  let (width, height) = view.image_size();
  // A letter or two leave little background in their own cells.
  let area = Area {
    x0: block.x0.saturating_sub(CELL),
    x1: (block.x1 + CELL).min(width),
    y0: block.y0.saturating_sub(CELL),
    y1: (block.y1 + CELL).min(height),
  };
  let mut counts: HashMap<u32, usize, BuildHasherDefault<ColorHasher>> = Default::default();
  let row = |y: usize| view.row(y, area.x0, area.x1 - 1).pixels;
  let mut y = area.y0;
  while y < area.y1 {
    // Most rows between two lines are the same.
    if counts.len() > MAX_COLORS {
      return None;
    }
    let pixels = row(y);
    let times = (y..area.y1).take_while(|&y| row(y) == pixels).count();
    for run in pixels.chunk_by(|a, b| a == b) {
      *counts.entry(run[0]).or_default() += run.len() * times;
    }
    y += times;
  }
  let (&color, _) = counts
    .iter()
    .max_by_key(|&(&color, &count)| (count, color))?;
  // With the shades of it that are no ink: backgrounds fade.
  let max_delta = max_delta(INK);
  let count: usize = counts
    .iter()
    .filter(|(&shade, _)| within(shade, color, max_delta))
    .map(|(_, &count)| count)
    .sum();
  let size = (area.x1 - area.x0) * (area.y1 - area.y0);
  (count as f64 >= BACKGROUND_SHARE * size as f64).then_some(color)
}

/// Letters of one line that touch, or overlap: their columns, and how much of
/// a pixel is free on either side within them.
#[derive(Clone, Copy, Debug)]
struct Letters {
  x0: usize,
  x1: usize,
  free: (f32, f32),
}

#[derive(Debug)]
struct Line {
  y0: usize,
  y1: usize,
  letters: Vec<Letters>,
}

impl Line {
  /// Gap before letters `index`, as a share of the height of the line.
  fn gap(&self, index: usize) -> f32 {
    let (before, after) = (&self.letters[index - 1], &self.letters[index]);
    ((after.x0 - before.x1) as f32 + before.free.1 + after.free.0) / (self.y1 - self.y0) as f32
  }
}

/// Pixels of one colour in a row.
#[derive(Clone, Copy, Debug)]
struct Run {
  y: usize,
  x0: usize,
  x1: usize,
  color: u32,
}

/// The ink around a block in one image.
struct Ink<'a> {
  view: View<'a>,
  background: u32,
  /// The block, and the part of the image it was looked for in.
  block: Area,
  around: Area,
  /// How strong the ink of each pixel of `around` is, 0 when it has none.
  ink: Vec<u8>,
  /// Runs of one colour that may be part of an underline, top to bottom.
  runs: Vec<Run>,
  /// Those that are.
  underlines: Vec<Run>,
}

impl<'a> Ink<'a> {
  fn new(view: View<'a>, block: Area, around: Area, background: u32) -> Self {
    let mut ink = Self {
      view,
      background,
      block,
      around,
      ink: vec![0; (around.x1 - around.x0) * (around.y1 - around.y0)],
      runs: Vec::new(),
      underlines: Vec::new(),
    };
    ink.find();
    ink.drop_rules();
    ink
  }

  fn at(&self, x: usize, y: usize) -> bool {
    self.strength(x, y) > 0
  }

  fn strength(&self, x: usize, y: usize) -> u8 {
    let around = &self.around;
    self.ink[(y - around.y0) * (around.x1 - around.x0) + x - around.x0]
  }

  /// Columns `x0..x1` of row `y`.
  fn row(&self, y: usize, x0: usize, x1: usize) -> &[u8] {
    let around = &self.around;
    let start = (y - around.y0) * (around.x1 - around.x0);
    &self.ink[start + x0 - around.x0..start + x1 - around.x0]
  }

  /// Find what is not the background, nor faint next to the text of the
  /// block, nor a long run of one colour: an underline joins the words above
  /// it.
  fn find(&mut self) {
    let (around, block) = (self.around, self.block);
    let columns = around.x1 - around.x0;
    let max_delta = max_delta(INK);
    let row = |y: usize| self.view.row(y, around.x0, around.x1 - 1).pixels;
    // The strongest ink of the block, rules included.
    let (mut strongest, mut rules) = (0, 0);
    // Where the runs of the last row start.
    let mut last_runs = 0;
    for y in around.y0..around.y1 {
      let start = (y - around.y0) * columns;
      let in_block = (block.y0..block.y1).contains(&y);
      // Most rows between two lines are the same.
      if y > around.y0 && row(y) == row(y - 1) {
        self.ink.copy_within(start - columns..start, start);
        let end = self.runs.len();
        for index in last_runs..end {
          let run = self.runs[index];
          self.runs.push(Run { y, ..run });
        }
        last_runs = end;
      } else {
        last_runs = self.runs.len();
        rules = 0;
        let mut x = around.x0;
        for run in row(y).chunk_by(|a, b| a == b) {
          let end = x + run.len();
          if !within(run[0], self.background, max_delta) {
            let strength = contrast(run[0], self.background) as u8;
            if run.len() >= UNDERLINE_PIECE.0 {
              self.runs.push(Run {
                y,
                x0: x,
                x1: end,
                color: run[0],
              });
            }
            if run.len() < RULE_WIDTH {
              self.ink[start + x - around.x0..start + end - around.x0].fill(strength);
            } else if x < block.x1 && end > block.x0 {
              rules = strength.max(rules);
            }
          }
          x = end;
        }
      }
      if in_block {
        let inside = &self.ink[start + block.x0 - around.x0..start + block.x1 - around.x0];
        strongest = inside.iter().copied().fold(strongest.max(rules), u8::max);
      }
    }
    let faint = (FAINT * f32::from(strongest)).ceil() as u8;
    for strength in &mut self.ink {
      if *strength < faint {
        *strength = 0;
      }
    }
  }

  /// Leave out the sides of cards and buttons, which join the lines of a
  /// text: what keeps its colour and its width over many rows.
  fn drop_rules(&mut self) {
    let Area { x0, x1, y0, y1 } = self.around;
    let mut rules = Vec::new();
    // One as tall as a rule has to be is on one of these rows.
    for y in (y0 + RULE_HEIGHT - 1..y1).step_by(RULE_HEIGHT) {
      let mut start = x0;
      for run in self.view.row(y, x0, x1 - 1).pixels.chunk_by(|a, b| a == b) {
        let end = start + run.len();
        let widest = (y1 - y0) / RULE_SLENDER;
        if run.len() <= widest && self.at(start, y) {
          let same = |y: &usize| {
            let wide = self
              .view
              .row(*y, start.max(x0 + 1) - 1, end.min(x1 - 1))
              .pixels;
            let at = usize::from(start > x0);
            wide[at..at + run.len()] == *run
              && (at == 0 || wide[0] != run[0])
              && (end == x1 || wide[wide.len() - 1] != run[0])
          };
          let top = (y0..y).rev().take_while(same).last().unwrap_or(y);
          let bottom = (y..y1).take_while(same).last().unwrap_or(y) + 1;
          if bottom - top >= RULE_HEIGHT.max(run.len() * RULE_SLENDER) {
            rules.push(Area {
              x0: start,
              x1: end,
              y0: top,
              y1: bottom,
            });
          }
        }
        start = end;
      }
    }
    for rule in rules {
      for y in rule.y0..rule.y1 {
        let start = (y - y0) * (x1 - x0);
        self.ink[start + rule.x0 - x0..start + rule.x1 - x0].fill(0);
      }
    }
  }

  /// The lines of the block: rows with ink in its columns, between rows
  /// without.
  fn lines(&mut self) -> Option<Vec<Line>> {
    let has_ink = |y: usize| {
      let row = self.row(y, self.block.x0, self.block.x1);
      row.iter().any(|&strength| strength > 0)
    };
    let (mut y0, mut y1) = (self.block.y0, self.block.y1.min(self.around.y1));
    while y0 > self.around.y0 && has_ink(y0) && has_ink(y0 - 1) {
      y0 -= 1;
    }
    while y1 > y0 && y1 < self.around.y1 && has_ink(y1 - 1) && has_ink(y1) {
      y1 += 1;
    }
    let mut bands: Vec<(usize, usize)> = Vec::new();
    for y in (y0..y1).filter(|&y| has_ink(y)) {
      match bands.last_mut() {
        Some(last) if last.1 == y => last.1 = y + 1,
        _ => bands.push((y, y + 1)),
      }
    }
    // The dot of an i, or an accent, alone above its line.
    let mut index = 1;
    while index < bands.len() {
      let (above, below) = (bands[index - 1], bands[index]);
      let (height, gap) = (below.1 - below.0, below.0 - above.1);
      if (above.1 - above.0) * 2 < height && gap * 4 <= height {
        bands[index].0 = above.0;
        bands.remove(index - 1);
      } else {
        index += 1;
      }
    }
    if bands.iter().any(|(y0, y1)| y1 - y0 > MAX_LINE) {
      return None;
    }
    // The corners of a card whose sides are rules are no text.
    let mut heights: Vec<usize> = bands.iter().map(|(y0, y1)| y1 - y0).collect();
    heights.sort_unstable();
    let middle = heights.get(heights.len() / 2).copied().unwrap_or(0);
    bands.retain(|(y0, y1)| (y1 - y0) as f32 >= SPECK * middle as f32);
    for index in 0..bands.len() {
      let below = bands.get(index + 1).map_or(self.around.y1, |next| next.0);
      self.find_underlines(bands[index], below);
    }
    Some(bands.iter().map(|&(y0, y1)| self.line(y0, y1)).collect())
  }

  /// Runs of row `y` among `runs`, in the order of rows.
  fn at_row(runs: &[Run], y: usize) -> &[Run] {
    let start = runs.partition_point(|run| run.y < y);
    let end = start + runs[start..].partition_point(|run| run.y == y);
    &runs[start..end]
  }

  /// What underlines words in row `y`, or strikes them through.
  fn underlines_at(&self, y: usize) -> &[Run] {
    Self::at_row(&self.underlines, y)
  }

  /// Take the underlines of a line out of its ink, for they join its words:
  /// thin rows of one colour that start and end where letters do. The rule
  /// of a table or of a card goes on past them.
  fn find_underlines(&mut self, line: (usize, usize), below: usize) {
    let (y0, y1) = line;
    let height = (y1 - y0) as f32;
    let share = |share: f32| (share * height).ceil() as usize;
    let bottom = Self::under(line).min(below);
    let (piece, near) = (share(UNDERLINE_PIECE.1), share(0.5));
    // Rows that hold one, and its pieces.
    let mut rows: Vec<(usize, Vec<Run>)> = Vec::new();
    let mut letters: Option<Vec<Letters>> = None;
    for y in y0..bottom {
      let long = share(if y < y1 { UNDERLINE.0 } else { UNDERLINE.1 });
      let runs = Self::at_row(&self.runs, y);
      // Each link of a line may have a colour of its own.
      let mut colors: Vec<u32> = runs
        .iter()
        .filter(|run| run.x1 - run.x0 >= long)
        .map(|run| run.color)
        .collect();
      colors.sort_unstable();
      colors.dedup();
      if colors.is_empty() {
        continue;
      }
      // Browsers cut an underline around the letters that go through it. A
      // link in several parts has other colours where they meet.
      let joined = |a: &Run, b: &Run| (a.x1..b.x0).all(|x| self.at(x, y));
      let skipped = |a: &Run, b: &Run| {
        (y - y0) as f32 >= STRUCK * height && b.x0 - a.x1 <= share(UNDERLINE_SKIP)
      };
      let mut spans: Vec<Vec<Run>> = Vec::new();
      for color in colors {
        let first = spans.len();
        for &run in runs {
          if run.color != color || run.x1 - run.x0 < piece {
            continue;
          }
          match spans[first..].last_mut() {
            Some(span) if skipped(&span[span.len() - 1], &run) => span.push(run),
            Some(span) if joined(&span[span.len() - 1], &run) => span.push(run),
            _ => spans.push(vec![run]),
          }
        }
      }
      let letters = letters.get_or_insert_with(|| self.line(y0, y1).letters);
      let mut pieces = Vec::new();
      for span in spans {
        let (x0, x1) = (span[0].x0, span[span.len() - 1].x1);
        // Or within a letter that goes through it.
        let through = |letters: &Letters, x: usize| {
          (y - y0) as f32 >= STRUCK * height && letters.x0 < x && x < letters.x1
        };
        let starts = |letters: &Letters| letters.x0.abs_diff(x0) <= near || through(letters, x0);
        let ends = |letters: &Letters| letters.x1.abs_diff(x1) <= near || through(letters, x1);
        if span.iter().any(|run| run.x1 - run.x0 >= long)
          && letters.iter().any(starts)
          && letters.iter().any(ends)
        {
          // With the pixel its ends share with the background.
          for (index, run) in span.iter().enumerate() {
            let next = span.get(index + 1).filter(|next| joined(run, next));
            pieces.push(Run {
              x0: run.x0.saturating_sub(1).max(self.around.x0),
              x1: next
                .map_or(run.x1 + 1, |next| next.x0 - 1)
                .min(self.around.x1),
              ..*run
            });
          }
        }
      }
      if !pieces.is_empty() {
        rows.push((y, pieces));
      }
    }
    let rows: Vec<Vec<(usize, Vec<Run>)>> = rows
      .chunk_by(|a, b| a.0 + 1 == b.0)
      .filter(|rows| rows.len() <= share(UNDERLINE_THICK).max(2))
      .map(|rows| rows.to_vec())
      .collect();
    for rows in rows {
      let within = |y: usize| rows[0].0 <= y && y <= rows[rows.len() - 1].0;
      // A dash has no letters over it.
      let (x0, x1) = rows
        .iter()
        .flat_map(|(_, pieces)| pieces)
        .fold((usize::MAX, 0), |(x0, x1), run| {
          (x0.min(run.x0), x1.max(run.x1))
        });
      let lettered = (x0..x1)
        .filter(|&x| (y0..y1).any(|y| !within(y) && self.at(x, y)))
        .count();
      if lettered * 2 < x1 - x0 {
        continue;
      }
      let columns = self.around.x1 - self.around.x0;
      for run in rows.into_iter().flat_map(|(_, pieces)| pieces) {
        let start = (run.y - self.around.y0) * columns;
        self.ink[start + run.x0 - self.around.x0..start + run.x1 - self.around.x0].fill(0);
        self.underlines.push(run);
      }
    }
  }

  /// Where the rows the underline of a line may be on end.
  fn under(line: (usize, usize)) -> usize {
    let height = (line.1 - line.0) as f32;
    line.1 + ((UNDERLINE_BELOW * height).ceil() as usize).max(3)
  }

  /// Ink of what strikes a word through, then of what underlines it, for one
  /// of its columns.
  fn underline_of(&self, word: &Area, line: (usize, usize)) -> [[f32; 3]; 2] {
    let height = (line.1 - line.0) as f32;
    let bottom = Self::under(line);
    let mut ink = [[0.0; 3]; 2];
    for run in &self.underlines {
      let columns = run.x1.min(word.x1).saturating_sub(run.x0.max(word.x0));
      if columns == 0 || !(line.0..bottom).contains(&run.y) {
        continue;
      }
      let under = (run.y - line.0) as f32 >= STRUCK * height;
      let color = ink_of(run.color, self.background);
      for (ink, channel) in ink[usize::from(under)].iter_mut().zip(color) {
        *ink += (channel * columns as i32) as f32 / (word.x1 - word.x0) as f32;
      }
    }
    ink
  }

  fn line(&self, y0: usize, y1: usize) -> Line {
    let (x0, x1) = (self.around.x0, self.around.x1);
    // The strongest ink of each column.
    let mut columns = vec![0u8; x1 - x0];
    for y in y0..y1 {
      for (strongest, &strength) in columns.iter_mut().zip(self.row(y, x0, x1)) {
        *strongest = strength.max(*strongest);
      }
    }
    let solid = columns.iter().copied().max().unwrap_or(0).max(1);
    let free = |x: usize| 1.0 - f32::from(columns[x]) / f32::from(solid);
    let mut letters = Vec::new();
    let mut start = 0;
    for run in columns.chunk_by(|&a, &b| (a > 0) == (b > 0)) {
      let end = start + run.len();
      if run[0] > 0 {
        letters.push(Letters {
          x0: x0 + start,
          x1: x0 + end,
          free: (free(start), free(end - 1)),
        });
      }
      start = end;
    }
    Line { y0, y1, letters }
  }

  /// Whether a line of the block, or a word it reaches, may go on past what
  /// was read.
  fn is_cut(&self, lines: &[Line], words: &[Place]) -> bool {
    let (width, height) = self.view.image_size();
    let around = &self.around;
    lines
      .iter()
      .any(|line| line.y0 == around.y0 && line.y0 > 0 || line.y1 == around.y1 && line.y1 < height)
      || words.iter().any(|word| {
        let area = &word.area;
        area.x0 == around.x0 && area.x0 > 0 || area.x1 == around.x1 && area.x1 < width
      })
  }

  /// The words of `line` the block reaches, cut at gaps over `gap`.
  fn words(&self, line: &Line, gap: f32) -> Vec<Place> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for (index, letters) in line.letters.iter().enumerate() {
      match spans.last_mut() {
        Some(last) if line.gap(index) <= gap => last.1 = letters.x1,
        _ => spans.push((letters.x0, letters.x1)),
      }
    }
    let mut areas: Vec<Area> = spans
      .into_iter()
      .filter_map(|(x0, x1)| {
        let has_ink = |y: &usize| self.row(*y, x0, x1).iter().any(|&strength| strength > 0);
        let y0 = (line.y0..line.y1).find(has_ink)?;
        let y1 = (y0..line.y1).rfind(has_ink)? + 1;
        Some(Area { x0, x1, y0, y1 })
      })
      .collect();
    // The sides of a button stand taller than its label, and make the line
    // as tall as they are.
    let height = |area: &Area| area.y1 - area.y0;
    let is_bar = |area: &Area| height(area) > BAR * (area.x1 - area.x0);
    let tallest = areas.iter().filter(|area| !is_bar(area)).map(height).max();
    if let Some(tallest) = tallest {
      areas.retain(|area| !is_bar(area) || 2 * height(area) <= 3 * tallest);
    }
    let y0 = areas.iter().map(|area| area.y0).min().unwrap_or(line.y0);
    let y1 = areas.iter().map(|area| area.y1).max().unwrap_or(line.y1);
    areas
      .into_iter()
      .filter(|area| area.x0 < self.block.x1 && area.x1 > self.block.x0)
      .map(|area| Place {
        area,
        line: (y0, y1),
      })
      .collect()
  }
}

/// Largest difference between the channels of two colours.
fn contrast(a: u32, b: u32) -> i32 {
  ink_of(a, b).into_iter().map(i32::abs).max().unwrap_or(0)
}

/// What a pixel adds to the background, channel by channel.
fn ink_of(pixel: u32, background: u32) -> [i32; 3] {
  let over_white = |pixel: u32| {
    let [r, g, b, a] = pixel.to_ne_bytes().map(i32::from);
    [r, g, b].map(|channel| 255 + (channel - 255) * a / 255)
  };
  let (pixel, background) = (over_white(pixel), over_white(background));
  [0, 1, 2].map(|channel| pixel[channel] - background[channel])
}

/// Where a word is in its image.
#[derive(Clone, Copy)]
struct Place {
  area: Area,
  /// Rows of the line it is on: words are marked at one height along it.
  line: (usize, usize),
}

/// A word of one image.
struct Word {
  place: Place,
  /// The ink of the word, darker than the background then lighter, channel by
  /// channel. `None` when it has none.
  planes: [Option<Plane>; 6],
  /// The one that tells all there is to know, for a word of one colour.
  of_one_color: Option<usize>,
  /// Strongest ink of a pixel.
  solid: i32,
  /// All of its ink, channel by channel: how bold it is, and its colour.
  total: [i64; 3],
  /// Ink of what strikes it through, then of what underlines it, for a column.
  underline: [[f32; 3]; 2],
}

/// The ink of a word in one channel: that of the columns before each one, row
/// by row. The difference of two is the ink between them, which a few columns
/// keep small: the sums may wrap.
struct Plane {
  sums: Vec<i16>,
  stride: usize,
}

/// Columns of a [`Plane`] on either side of the word.
const PAD: usize = STROKE + 1;

impl Plane {
  /// Ink of a word `width` wide and `height` tall, 0 to 255 for each pixel.
  fn new(width: usize, height: usize, ink: impl Fn(usize, usize) -> i32) -> Self {
    let stride = width + 2 * PAD;
    let mut sums = vec![0i16; stride * height];
    for (y, row) in sums.chunks_exact_mut(stride).enumerate() {
      let mut sum = 0i16;
      for x in 0..width {
        sum = sum.wrapping_add(ink(x, y) as i16);
        row[PAD + x + 1] = sum;
      }
      row[PAD + width + 1..].fill(sum);
    }
    Self { sums, stride }
  }

  /// Ink of a pixel of the word, 0 around it.
  fn at(&self, x: isize, y: isize) -> i16 {
    let column = usize::try_from(x + PAD as isize).ok();
    let pair = column.and_then(|x| self.row(y)?.get(x..x + 2));
    pair.map_or(0, |pair| pair[1].wrapping_sub(pair[0]))
  }

  fn row(&self, y: isize) -> Option<&[i16]> {
    let start = usize::try_from(y).ok()? * self.stride;
    self.sums.get(start..start + self.stride)
  }
}

/// Whether the ink of `row` is in `other` too, a pixel away at most and give
/// or take `most`: over a few columns, `other` has as much in those and the
/// one on either side.
fn carried(row: Option<&[i16]>, other: Option<&[i16]>, most: i16) -> bool {
  let Some(row) = row else { return true };
  (1..=STROKE).all(|wide| {
    // No early exit: that is what lets it compare several columns at once.
    let excess = match other {
      Some(other) => row[1..]
        .iter()
        .zip(&row[1 + wide..])
        .zip(other.iter().zip(&other[2 + wide..]))
        .map(|((a, b), (c, d))| b.wrapping_sub(*a).wrapping_sub(d.wrapping_sub(*c)))
        .fold(i16::MIN, i16::max),
      None => row
        .iter()
        .zip(&row[wide..])
        .map(|(a, b)| b.wrapping_sub(*a))
        .fold(i16::MIN, i16::max),
    };
    excess <= most
  })
}

impl Word {
  fn new(source: &Ink, place: Place) -> Self {
    let area = place.area;
    let (width, height) = (area.x1 - area.x0, area.y1 - area.y0);
    let mut ink = vec![[0i32; 3]; width * height];
    let mut solid = 1;
    let mut total = [0; 3];
    // The most ink of either sign a pixel has, channel by channel.
    let mut strongest = [0; 6];
    for y in area.y0..area.y1 {
      let underlines = source.underlines_at(y);
      let row = source.view.row(y, area.x0, area.x1 - 1).pixels;
      let ink = &mut ink[(y - area.y0) * width..][..width];
      for (x, (&pixel, ink)) in row.iter().zip(ink).enumerate() {
        let column = area.x0 + x;
        if pixel == source.background
          || underlines
            .iter()
            .any(|line| (line.x0..line.x1).contains(&column))
        {
          continue;
        }
        *ink = ink_of(pixel, source.background);
        for (channel, &ink) in ink.iter().enumerate() {
          total[channel] += i64::from(ink);
          let plane = &mut strongest[channel + if ink > 0 { 3 } else { 0 }];
          *plane = ink.abs().max(*plane);
          solid = solid.max(ink.abs());
        }
      }
    }
    // Text of one colour has the same shape in every channel.
    let lead = (0..3)
      .max_by_key(|&channel| total[channel].abs())
      .unwrap_or(0);
    let of_one_color = total[lead] != 0
      && ink.iter().all(|ink| {
        (0..3).all(|channel| {
          let apart = i64::from(ink[lead]) * total[channel] - i64::from(ink[channel]) * total[lead];
          apart.abs() <= SHADE * total[lead].abs()
        })
      });
    let planes = std::array::from_fn(|plane| {
      let (channel, sign) = (plane % 3, if plane < 3 { -1 } else { 1 });
      (strongest[plane] > 0).then(|| {
        Plane::new(width, height, |x, y| {
          (sign * ink[y * width + x][channel]).max(0)
        })
      })
    });
    Self {
      place,
      planes,
      of_one_color: of_one_color.then_some(lead + if total[lead] > 0 { 3 } else { 0 }),
      solid,
      total,
      underline: source.underline_of(&area, place.line),
    }
  }

  fn size(&self) -> (usize, usize) {
    let area = &self.place.area;
    (area.x1 - area.x0, area.y1 - area.y0)
  }

  /// How many rows further down its box the other word is drawn, when each
  /// covers the other: the ink of one moved by less than a pixel along its
  /// rows gives the other. Boxes a row apart line up at their top or at their
  /// bottom.
  fn covers(&self, other: &Word) -> Option<isize> {
    let ((width, height), (other_width, other_height)) = (self.size(), other.size());
    if width.abs_diff(other_width) > 1 || height.abs_diff(other_height) > 1 {
      return None;
    }
    let share = (SAME_WORD_BY_ROW * height as f32).clamp(SAME_WORD.0, SAME_WORD.1);
    let most = (share * self.solid.max(other.solid) as f32) as i16;
    let bottom = other_height as isize - height as isize;
    // Their colours are the same: that is told first.
    let planes = match (self.of_one_color, other.of_one_color) {
      (Some(a), Some(b)) if a == b => a..a + 1,
      _ => 0..self.planes.len(),
    };
    let fits = |down: isize| {
      planes.clone().all(|plane| {
        let (a, b) = (&self.planes[plane], &other.planes[plane]);
        (down.min(0)..height.max(other_height) as isize).all(|y| {
          let a = a.as_ref().and_then(|plane| plane.row(y));
          let b = b.as_ref().and_then(|plane| plane.row(y + down));
          carried(a, b, most) && carried(b, a, most)
        })
      })
    };
    if fits(0) {
      Some(0)
    } else {
      (bottom != 0 && fits(bottom)).then_some(bottom)
    }
  }

  /// How much more ink one of the two words has than the other, in the
  /// channel where they differ the most, as a share of the ink they have.
  fn fading(&self, other: &Word) -> f32 {
    let channels = || self.total.iter().zip(&other.total);
    let most = channels().map(|(a, b)| a.abs().max(b.abs())).max();
    let apart = channels().map(|(a, b)| (a - b).abs()).max();
    apart.unwrap_or(0) as f32 / most.unwrap_or(0).max(1) as f32
  }

  /// Whether both are underlined, or struck through, the same way.
  fn same_underline(&self, other: &Word) -> bool {
    let mut kinds = self.underline.iter().zip(&other.underline);
    kinds.all(|(a, b)| {
      let ink = a
        .iter()
        .chain(b)
        .fold(0.0, |most: f32, ink| most.max(ink.abs()));
      let most = (SAME_UNDERLINE.0 * ink).max(SAME_UNDERLINE.1);
      a.iter().zip(b).all(|(a, b)| (a - b).abs() <= most)
    })
  }

  /// Whether both are drawn at the same fraction of a pixel, the other `down`
  /// rows further down its box, whatever their colours: each pixel then has
  /// the same share of the ink of its word. A column at the edge of one may be
  /// too faint to be in the box of the other.
  fn same_shape(&self, other: &Word, down: isize) -> bool {
    let most = SAME_SHAPE * self.solid.max(other.solid) as f32;
    let ((width, height), (other_width, other_height)) = (self.size(), other.size());
    let right = other_width as isize - width as isize;
    let shares = |plane: usize, right: isize| {
      let (a, b) = (&self.planes[plane], &other.planes[plane]);
      let (from, to) = (self.total[plane % 3], other.total[plane % 3]);
      let ratio = if from == 0 {
        1.0
      } else {
        to as f32 / from as f32
      };
      (down.min(0)..height.max(other_height) as isize).all(|y| {
        (right.min(0)..width.max(other_width) as isize).all(|x| {
          let ink = |plane: &Option<Plane>, x: isize, y: isize| {
            plane
              .as_ref()
              .map_or(0.0, |plane| f32::from(plane.at(x, y)))
          };
          (ink(a, x, y) * ratio - ink(b, x + right, y + down)).abs() <= most
        })
      })
    };
    let fits = |right: isize| (0..self.planes.len()).all(|plane| shares(plane, right));
    fits(0) || right != 0 && fits(right)
  }

  fn same(&self, other: &Word) -> bool {
    let fading = self.fading(other);
    if fading > SAME_INK || !self.same_underline(other) {
      return false;
    }
    // Drawn alike, less ink is another colour.
    let down = self.covers(other);
    down.is_some_and(|down| fading <= SAME_COLOR || !self.same_shape(other, down))
  }
}

/// Where words end: between the gaps within words and those between them,
/// as shares of the height of a line.
fn word_gap(lines: &[&Line]) -> f32 {
  let (least, most) = WORD_GAP;
  let mut gaps: Vec<f32> = lines
    .iter()
    .flat_map(|line| (1..line.letters.len()).map(|index| line.gap(index)))
    .filter(|&gap| gap < 2.0 * most)
    .collect();
  gaps.sort_by(f32::total_cmp);
  // The widest step between two gaps of the block, among those that can be
  // the one from letters to words.
  gaps
    .windows(2)
    .filter(|pair| pair[1] > least && pair[0] < most && pair[1] - pair[0] >= WORD_GAP_STEP)
    .map(|pair| {
      (
        pair[1] - pair[0],
        ((pair[0] + pair[1]) / 2.0).clamp(least, most),
      )
    })
    .max_by(|a, b| a.0.total_cmp(&b.0))
    .map_or(DEFAULT_WORD_GAP, |(_, middle)| middle)
}

/// A word of the base that is gone, and the word of the head it would be
/// before.
type Gone = (usize, usize);

/// The words of either side the other does not have, as a text diff finds
/// them: matched in order, so as to keep the most text. `None` when there
/// are too many to compare.
fn unmatched(base: &[Word], head: &[Word], pairs: &mut usize) -> Option<(Vec<Gone>, Vec<usize>)> {
  let shared =
    |a: &mut dyn Iterator<Item = (&Word, &Word)>| a.take_while(|(a, b)| a.same(b)).count();
  let start = shared(&mut base.iter().zip(head));
  let end = shared(&mut base[start..].iter().rev().zip(head[start..].iter().rev()));
  let (base, head) = (
    &base[start..base.len() - end],
    &head[start..head.len() - end],
  );
  let (rows, columns) = (base.len(), head.len());
  *pairs = pairs.checked_sub(rows * columns)?;
  let same: Vec<bool> = base
    .iter()
    .flat_map(|base| head.iter().map(|head| base.same(head)))
    .collect();
  let stride = columns + 1;
  let mut kept = vec![0usize; (rows + 1) * stride];
  for row in (0..rows).rev() {
    for column in (0..columns).rev() {
      let skip = kept[(row + 1) * stride + column].max(kept[row * stride + column + 1]);
      kept[row * stride + column] = if same[row * columns + column] {
        skip.max(kept[(row + 1) * stride + column + 1] + base[row].size().0)
      } else {
        skip
      };
    }
  }
  let (mut removed, mut added) = (Vec::new(), Vec::new());
  let (mut row, mut column) = (0, 0);
  while row < rows || column < columns {
    let here = |row: usize, column: usize| kept[row * stride + column];
    if row < rows
      && column < columns
      && same[row * columns + column]
      && here(row, column) == here(row + 1, column + 1) + base[row].size().0
    {
      (row, column) = (row + 1, column + 1);
    } else if column == columns || row < rows && here(row + 1, column) >= here(row, column + 1) {
      removed.push((start + row, start + column));
      row += 1;
    } else {
      added.push(start + column);
      column += 1;
    }
  }
  Some((removed, added))
}

/// The words that are the same, but higher or lower on their line than the
/// words around them now are: each of them in the base and in the head.
fn out_of_line(
  base: &[Word],
  head: &[Word],
  removed: &[Gone],
  added: &[usize],
) -> Vec<(usize, usize)> {
  let kept = |index: &usize| {
    removed
      .binary_search_by_key(index, |&(gone, _)| gone)
      .is_err()
  };
  let base_kept = (0..base.len()).filter(kept);
  let head_kept = (0..head.len()).filter(|index| added.binary_search(index).is_err());
  // How far down each went. Those that went from one line to one other are a
  // text that moved as one.
  let mut lines: HashMap<_, Vec<(usize, usize, isize)>> = HashMap::new();
  for (b, h) in base_kept.zip(head_kept) {
    let (before, after) = (&base[b], &head[h]);
    let down = before.covers(after).unwrap_or(0);
    let down = after.place.area.y0 as isize - before.place.area.y0 as isize + down;
    let line = (before.place.line, after.place.line);
    lines.entry(line).or_default().push((b, h, down));
  }
  let mut out = Vec::new();
  for words in lines.values() {
    // As most of the text did, or least far when it is split evenly.
    let went = |down: isize| -> usize {
      let words = words.iter().filter(|word| word.2 == down);
      words.map(|&(b, ..)| base[b].size().0).sum()
    };
    let most = words
      .iter()
      .map(|word| word.2)
      .max_by_key(|&down| (went(down), -down.abs()));
    out.extend(
      words
        .iter()
        .filter(|word| Some(word.2) != most)
        .map(|&(b, h, _)| (b, h)),
    );
  }
  out
}

/// Whether what differs in a block is for the most part on its lines.
fn explains(page: &Page, block: Area, lines: &[Area]) -> bool {
  let (mut total, mut explained) = (0u64, 0u64);
  for y in block.y0..block.y1 {
    total += page.count(y, block.x0, block.x1);
    for line in lines.iter().filter(|line| (line.y0..line.y1).contains(&y)) {
      let (x0, x1) = (line.x0.max(block.x0), line.x1.min(block.x1));
      explained += page.count(y, x0, x1);
    }
  }
  (total - explained) as f64 <= UNEXPLAINED * total as f64
}

/// What may still be read in this diff: how long it takes has to have a limit.
struct Left {
  pixels: usize,
  pairs: usize,
}

/// The height of the middle one of `blocks`.
fn usual_height(blocks: &[Area]) -> usize {
  let mut heights: Vec<usize> = blocks.iter().map(|block| block.y1 - block.y0).collect();
  heights.sort_unstable();
  heights[heights.len() / 2]
}

/// Read one block as text, when it is. It is made of blocks `height` tall.
fn read_block(
  page: &Page,
  base: View,
  head: View,
  (block, height): (Area, usize),
  moved: &Moved,
  left: &mut Left,
) -> Option<WordChange> {
  // Rows facing a blank are new or gone, and the blank says so.
  if (block.y0..block.y1).all(|y| page.base.0[y].is_none() || page.head.0[y].is_none()) {
    return None;
  }
  let side = |rows: &Rows| {
    let (y0, y1) = rows.sources(block.y0, block.y1)?;
    Some(Area { y0, y1, ..block })
  };
  let cut = |view: View, mut area: Area| {
    let (width, height) = view.image_size();
    area.x1 = area.x1.min(width);
    area.y1 = area.y1.min(height);
    (area.x0 < area.x1 && area.y0 < area.y1).then_some(area)
  };
  let base_block = cut(base, side(&page.base)?)?;
  let head_block = cut(head, side(&page.head)?)?;
  let around = |view: View, block: Area, margin: (usize, usize)| {
    let (width, height) = view.image_size();
    Area {
      x0: block.x0.saturating_sub(margin.0),
      x1: (block.x1 + margin.0).min(width),
      y0: block.y0.saturating_sub(margin.1),
      y1: (block.y1 + margin.1).min(height),
    }
  };
  let mut backgrounds = None;
  let mut read = |margin: (usize, usize)| {
    let base_around = around(base, base_block, margin);
    let head_around = around(head, head_block, margin);
    let size = |area: &Area| (area.x1 - area.x0) * (area.y1 - area.y0);
    left.pixels = left
      .pixels
      .checked_sub(size(&base_around) + size(&head_around))?;
    // Before looking for ink: a picture has no background, and costs more.
    let (base_background, head_background) = match backgrounds {
      Some(backgrounds) => backgrounds,
      None => *backgrounds.insert((background(base, base_block)?, background(head, head_block)?)),
    };
    if !within(base_background, head_background, max_delta(0.02)) {
      return None;
    }
    let mut base_ink = Ink::new(base, base_block, base_around, base_background);
    let mut head_ink = Ink::new(head, head_block, head_around, head_background);
    let (base_lines, head_lines) = (base_ink.lines()?, head_ink.lines()?);
    let gap = word_gap(&base_lines.iter().chain(&head_lines).collect::<Vec<_>>());
    let places = |ink: &Ink, lines: &[Line]| -> Vec<Place> {
      lines.iter().flat_map(|line| ink.words(line, gap)).collect()
    };
    let base_places = places(&base_ink, &base_lines);
    let head_places = places(&head_ink, &head_lines);
    let is_cut =
      base_ink.is_cut(&base_lines, &base_places) || head_ink.is_cut(&head_lines, &head_places);
    Some((is_cut, base_ink, head_ink, base_places, head_places))
  };
  let margin = |times: usize, least: usize, most: usize| (times * height).max(least).min(most);
  let mut found = read((
    margin(MARGIN.0, LEAST_MARGIN.0, MOST_MARGIN.0 / 2),
    margin(MARGIN.1, LEAST_MARGIN.1, MOST_MARGIN.1),
  ))?;
  if found.0 {
    found = read(MOST_MARGIN)?;
  }
  let (_, base_ink, head_ink, mut base_places, mut head_places) = found;
  let width = page.mask.width() as usize;
  let (mut lines, mut read) = marked(&base_ink, &base_places, &page.base, block, width);
  let (head_lines, head_read) = marked(&head_ink, &head_places, &page.head, block, width);
  lines.extend(head_lines);
  read.extend(head_read);
  let lines = page.without_unread(&merge_overlapping(lines), &read);
  if !explains(page, block, &lines) {
    return None;
  }
  // What moved is accounted for already, and is no part of this text.
  let stayed = |place: &Place, moved: &[Rect]| {
    let area = &place.area;
    let (x, y) = ((area.x0 + area.x1) / 2, (area.y0 + area.y1) / 2);
    !moved.iter().any(|rect| holds(rect, x, y))
  };
  base_places.retain(|place| stayed(place, &moved.base));
  head_places.retain(|place| stayed(place, &moved.head));
  let words = |ink: &Ink, places: &[Place]| -> Vec<Word> {
    places.iter().map(|&place| Word::new(ink, place)).collect()
  };
  let base_words = words(&base_ink, &base_places);
  let head_words = words(&head_ink, &head_places);
  let (mut removed, mut added) = unmatched(&base_words, &head_words, &mut left.pairs)?;
  for (base, head) in out_of_line(&base_words, &head_words, &removed, &added) {
    removed.push((base, head));
    added.push(head);
  }
  removed.sort_unstable();
  added.sort_unstable();

  // A word whose pixels are all where they were has not changed, whatever
  // it was matched with.
  let differs = |word: &Place, rows: &Rows| {
    let (x0, x1) = (word.area.x0, word.area.x1);
    // Its underline is under it, in one image or in both.
    let under = word.area.y1..Ink::under(word.line);
    let underline_differs = |y: usize| {
      let rows = [(&base_ink, &page.base), (&head_ink, &page.head)];
      rows.into_iter().any(|(ink, rows)| {
        let runs = rows.0[y].map_or(&[][..], |y| ink.underlines_at(y));
        let mut runs = runs.iter();
        runs.any(|run| page.count(y, run.x0.max(x0), run.x1.min(x1)) > 0)
      })
    };
    (block.y0..block.y1).any(|y| match rows.0[y] {
      Some(source) if under.contains(&source) => underline_differs(y),
      Some(source) if (word.area.y0..word.area.y1).contains(&source) => {
        let alone = page.base.0[y].is_none() || page.head.0[y].is_none();
        alone || page.count(y, word.area.x0, word.area.x1) > 0
      }
      _ => false,
    })
  };
  // Words in a row are one change.
  let pick = |words: &[Place], indices: &[usize], rows: &Rows| -> Vec<Rect> {
    let mut phrases: Vec<(usize, Area)> = Vec::new();
    for &index in indices {
      let word = &words[index];
      if !differs(word, rows) {
        continue;
      }
      let (y0, y1) = word.line;
      let area = Area {
        y0,
        y1,
        ..word.area
      };
      match phrases.last_mut() {
        Some((last, phrase))
          if *last + 1 == index
            && (phrase.y0, phrase.y1) == word.line
            && area.x0 <= phrase.x1 + (y1 - y0) =>
        {
          (*last, *phrase) = (index, phrase.union(&area));
        }
        _ => phrases.push((index, area)),
      }
    }
    phrases.iter().map(|(_, area)| area.rect()).collect()
  };
  let cut = cuts(
    removed
      .iter()
      .filter(|&&(index, _)| differs(&base_places[index], &page.base))
      .map(|&(_, before)| before),
    &added,
    &head_places,
    head.image_size().0,
  );
  let removed: Vec<usize> = removed.iter().map(|&(index, _)| index).collect();
  let removed = pick(&base_places, &removed, &page.base);
  let added = pick(&head_places, &added, &page.head);
  if removed.is_empty() && added.is_empty() {
    return None;
  }

  Some(WordChange {
    hidden: lines.iter().map(Area::rect).collect(),
    removed,
    added,
    cut,
  })
}

/// Where words are gone from a text, in the words it has left: before each of
/// `positions`, unless one of the `added` words is there instead. The image is
/// `width` wide.
fn cuts(
  positions: impl Iterator<Item = usize>,
  added: &[usize],
  head: &[Place],
  width: usize,
) -> Vec<Rect> {
  let is_new = |index: usize| added.binary_search(&index).is_ok();
  let mut cuts = Vec::new();
  let mut last = None;
  for position in positions {
    let before = position.checked_sub(1);
    if last == Some(position) || is_new(position) || before.is_some_and(is_new) {
      continue;
    }
    last = Some(position);
    let before = before.map(|index| &head[index]);
    let after = head.get(position);
    let space = |line: (usize, usize)| (line.1 - line.0) / 4;
    // Wider than a gutter, it is no space between two words.
    let widest = |line: (usize, usize)| GUTTER.max(line.1 - line.0);
    let area = match (before, after) {
      (Some(before), Some(after))
        if before.line == after.line
          && before.area.x1 < after.area.x0
          && after.area.x0 - before.area.x1 <= widest(before.line) =>
      {
        (before.area.x1, after.area.x0, before.line)
      }
      (Some(before), _) => {
        // Over the end of the word when it touches the edge of the image.
        let x1 = (before.area.x1 + space(before.line)).min(width);
        (before.area.x1.min(x1 - 1), x1, before.line)
      }
      (None, Some(after)) => {
        let x = after.area.x0;
        let x0 = x.saturating_sub(space(after.line));
        (x0, x.max(x0 + 1), after.line)
      }
      (None, None) => continue,
    };
    let (x0, x1, (y0, y1)) = area;
    if x0 < x1 {
      cuts.push(Area { x0, x1, y0, y1 }.rect());
    }
  }
  cuts
}

/// The rows and columns of the mask the words of an image are on, line by
/// line, then those of each word and underline on them.
fn marked(
  ink: &Ink,
  words: &[Place],
  rows: &Rows,
  block: Area,
  width: usize,
) -> (Vec<Area>, Vec<Area>) {
  let mut lines: Vec<Area> = Vec::new();
  for word in words {
    let (y0, y1) = word.line;
    match lines.last_mut() {
      Some(line) if (line.y0, line.y1) == word.line => *line = line.union(&word.area),
      _ => lines.push(Area {
        y0,
        y1,
        ..word.area
      }),
    }
  }
  let mut read = Vec::new();
  let lines = lines
    .into_iter()
    .filter_map(|line| {
      let inside = |y: &usize| rows.0[*y].is_some_and(|y| (line.y0..line.y1).contains(&y));
      let start = block.y0.saturating_sub(MAX_LINE);
      let end = (block.y1 + MAX_LINE).min(rows.0.len());
      let y0 = (start..end).find(inside)?;
      let past = |y: &usize| rows.0[*y].is_some_and(|y| y >= line.y1);
      let end = (y0..end).find(past).unwrap_or(end);
      let y1 = (y0..end).rfind(inside)? + 1;
      // With the pixel around a letter that rendering it anew may reach.
      let (y0, y1) = (y0.saturating_sub(1), (y1 + 1).min(rows.0.len()));
      let mut keep = |x0: usize, x1: usize| {
        read.push(Area {
          x0: x0.saturating_sub(FRINGE),
          x1: x1 + FRINGE,
          y0,
          y1,
        });
      };
      for word in words.iter().filter(|word| word.line == (line.y0, line.y1)) {
        keep(word.area.x0, word.area.x1);
      }
      let under = line.y0..Ink::under((line.y0, line.y1));
      for run in ink.underlines.iter().filter(|run| under.contains(&run.y)) {
        keep(run.x0, run.x1);
      }
      Some(Area {
        x0: line.x0.saturating_sub(1),
        x1: (line.x1 + 1).min(width),
        y0,
        y1,
      })
    })
    .collect();
  (lines, read)
}

/// Where what moved is, in each image.
#[derive(Default)]
struct Moved {
  base: Vec<Rect>,
  head: Vec<Rect>,
}

/// The texts of the diff some words of which changed, top to bottom.
pub(crate) fn detect(input: &Input, report: Option<&ShiftReport>) -> Vec<WordChange> {
  let alignment = report.and_then(|report| report.alignment.as_ref());
  let in_place = |view: &View| -> Rows {
    let rows = view.image_size().1;
    Rows((0..view.height).map(|y| (y < rows).then_some(y)).collect())
  };
  let page = match alignment {
    Some(alignment) => {
      let rows = |runs: &[crate::align::AlignedRows]| {
        let mut sources = vec![None; alignment.height as usize];
        for run in runs {
          for row in 0..run.height as usize {
            sources[run.y as usize + row] = Some(run.source_y as usize + row);
          }
        }
        Rows(sources)
      };
      Page {
        mask: Cow::Borrowed(&alignment.mask),
        base: rows(&alignment.base),
        head: rows(&alignment.head),
      }
    }
    None => Page {
      mask: match report {
        Some(report) => Cow::Owned(input.mask.without(&report.hidden)),
        None => Cow::Borrowed(input.mask),
      },
      base: in_place(&input.base),
      head: in_place(&input.head),
    },
  };
  let mut moved = Moved::default();
  for segment in report.iter().flat_map(|report| &report.segments) {
    let rect = |x: i64, y: u32| Rect {
      x: x.max(0) as u32,
      y,
      width: segment.width,
      height: segment.height,
    };
    moved
      .base
      .push(rect(segment.x as i64 - segment.dx, segment.base_y));
    moved.head.push(rect(segment.x as i64, segment.head_y));
  }
  let blocks = page.blocks(input.base, input.head);
  let mut left = Left {
    pixels: MAX_READ,
    pairs: MAX_PAIRS,
  };
  let mut read = |block: Area, usual: usize| {
    let (width, height) = (block.x1 - block.x0, block.y1 - block.y0);
    // Taller than a line and that slender, it is a rule. A column of numbers
    // may be too, but has rows between them.
    if height > MAX_LINE.max(width * RULE_SLENDER) && page.is_solid(input.base, input.head, &block)
    {
      return None;
    }
    read_block(
      &page,
      input.base,
      input.head,
      (block, usual),
      &moved,
      &mut left,
    )
  };
  let is_one_line = |block: &Area| page.is_solid(input.base, input.head, block);
  let is_apart = |a: &Area, b: &Area| {
    page.is_gutter(input.base, input.head, a, b) || page.is_boxed(input.base, input.head, a, b)
  };
  let changes: Vec<WordChange> = paragraphs(blocks, is_one_line, is_apart)
    .into_iter()
    .flat_map(cut_tall)
    .flat_map(|paragraph| {
      let whole = paragraph
        .iter()
        .copied()
        .reduce(|a, b| a.union(&b))
        .and_then(|whole| read(whole, usual_height(&paragraph)));
      match whole {
        Some(change) => vec![change],
        // Not one text, but some of it may be.
        None if paragraph.len() > 1 => paragraph
          .into_iter()
          .filter_map(|block| read(block, block.y1 - block.y0))
          .collect(),
        None => Vec::new(),
      }
    })
    .collect();
  let mut changes = join_shared_lines(changes);
  changes.sort_by_key(|change| change.hidden.first().map(|line| (line.y, line.x)));
  changes
}

/// Make one change of those that hold the same line: two blocks on either
/// side of words that did not change are both read with them. So no two
/// areas to hide overlap, and no word is told twice.
fn join_shared_lines(changes: Vec<WordChange>) -> Vec<WordChange> {
  let areas = |rects: &[Rect]| rects.iter().map(Area::of).collect::<Vec<_>>();
  let meet = |a: &WordChange, b: &WordChange| {
    let b = areas(&b.hidden);
    let mut a = areas(&a.hidden).into_iter();
    a.any(|a| b.iter().any(|b| a.overlaps(b)))
  };
  let join = |a: Vec<Rect>, b: Vec<Rect>| -> Vec<Rect> {
    let all = [areas(&a), areas(&b)].concat();
    merge_overlapping(all).iter().map(Area::rect).collect()
  };
  let mut joined: Vec<WordChange> = Vec::new();
  for mut change in changes {
    while let Some(other) = joined.iter().position(|other| meet(other, &change)) {
      let other = joined.remove(other);
      change = WordChange {
        hidden: join(other.hidden, change.hidden),
        removed: join(other.removed, change.removed),
        added: join(other.added, change.added),
        cut: join(other.cut, change.cut),
      };
    }
    joined.push(change);
  }
  joined
}

#[cfg(test)]
mod tests {
  use super::*;

  fn area(x0: usize, x1: usize, y0: usize, y1: usize) -> Area {
    Area { x0, x1, y0, y1 }
  }

  #[test]
  fn merges_areas_that_come_to_overlap() {
    // The last two only meet the first once they are one.
    let areas = vec![
      area(0, 10, 0, 10),
      area(30, 40, 0, 10),
      area(8, 32, 8, 12),
      area(0, 10, 20, 30),
    ];
    assert_eq!(
      merge_overlapping(areas),
      [area(0, 40, 0, 12), area(0, 10, 20, 30)]
    );
  }

  #[test]
  fn gathers_the_lines_of_a_text() {
    // Two lines of a heading, the second one starting to the left.
    let heading = vec![area(392, 856, 64, 144), area(48, 328, 152, 232)];
    let one = paragraphs(heading.clone(), |_| true, |_, _| false);
    assert_eq!(one, std::slice::from_ref(&heading));
    // The items of a menu.
    let menu = vec![area(0, 40, 0, 16), area(64, 120, 0, 16)];
    let one = paragraphs(menu.clone(), |_| true, |_, _| false);
    assert_eq!(one, std::slice::from_ref(&menu));
    // The same, as columns of a few lines each.
    let columns = paragraphs(menu.clone(), |_| false, |_, _| false);
    assert_eq!(columns, [vec![menu[0]], vec![menu[1]]]);
    // A gutter where the start of the first line would be.
    let columns = paragraphs(heading.clone(), |_| true, |_, _| true);
    assert_eq!(columns, [vec![heading[0]], vec![heading[1]]]);
    // Columns apart, and lines further apart than they are tall.
    for (a, b) in [
      (area(0, 200, 0, 80), area(232, 400, 16, 96)),
      (area(0, 200, 0, 16), area(0, 200, 48, 64)),
    ] {
      assert_eq!(
        paragraphs(vec![a, b], |_| true, |_, _| false),
        [vec![a], vec![b]]
      );
    }
  }

  #[test]
  fn cuts_a_page_where_its_blocks_are_far_apart() {
    let lines = |from: usize, count: usize| -> Vec<Area> {
      let line = |index| area(0, 200, from + index * 40, from + index * 40 + 16);
      (0..count).map(line).collect()
    };
    let text = lines(0, 20);
    assert_eq!(cut_tall(text.clone()), std::slice::from_ref(&text));
    // A wider gap after the fifth line.
    let (above, below) = (lines(0, 5), lines(220, 19));
    let page = [above.clone(), below.clone()].concat();
    assert_eq!(cut_tall(page), [above, below]);
    // The same gap everywhere: in two.
    let halves = cut_tall(lines(0, 30));
    assert_eq!(halves, [lines(0, 15), lines(600, 15)]);
    // Large letters make a taller text.
    let large: Vec<Area> = (0..18).map(|y| area(0, 900, y * 80, y * 80 + 48)).collect();
    assert_eq!(cut_tall(large.clone()), [large]);
  }

  fn line(gaps: &[usize]) -> Line {
    let mut x = 0;
    let letters = std::iter::once(&0)
      .chain(gaps)
      .map(|gap| {
        x += gap + 4;
        Letters {
          x0: x - 4,
          x1: x,
          free: (0.0, 0.0),
        }
      })
      .collect();
    Line {
      y0: 0,
      y1: 20,
      letters,
    }
  }

  #[test]
  fn tells_gaps_between_words_from_those_within() {
    // Letters 1 or 2 pixels apart and words 6 or 7, in a line of 20.
    let gap = word_gap(&[&line(&[1, 2, 6, 1]), &line(&[2, 7, 1])]);
    assert!((0.1..0.3).contains(&gap), "{gap}");
    assert!((gap - 0.2).abs() < 1e-6);
    // One word: nothing to tell apart, whatever its letters.
    assert_eq!(word_gap(&[&line(&[2, 3, 3, 2])]), DEFAULT_WORD_GAP);
    assert_eq!(word_gap(&[]), DEFAULT_WORD_GAP);
  }

  /// Words told apart by their width.
  fn text(widths: &[usize]) -> Vec<Word> {
    let word = |&width: &usize| Word {
      place: Place {
        area: area(0, width, 0, 1),
        line: (0, 1),
      },
      planes: std::array::from_fn(|_| Some(Plane::new(width, 1, |_, _| 100))),
      of_one_color: None,
      solid: 100,
      total: [100 * width as i64; 3],
      underline: Default::default(),
    };
    widths.iter().map(word).collect()
  }

  #[test]
  fn matches_words_in_reading_order() {
    let found = |base: &[usize], head: &[usize]| {
      let (removed, added) = unmatched(&text(base), &text(head), &mut 100).unwrap();
      let removed: Vec<usize> = removed.iter().map(|&(index, _)| index).collect();
      (removed, added)
    };
    assert_eq!(found(&[10, 20, 30], &[10, 20, 30]), (vec![], vec![]));
    assert_eq!(
      found(&[10, 20, 30], &[10, 40, 50, 30]),
      (vec![1], vec![1, 2])
    );
    assert_eq!(found(&[], &[10, 20]), (vec![], vec![0, 1]));
    // Swapped: the longest stays.
    assert_eq!(found(&[10, 80], &[80, 10]), (vec![0], vec![1]));
    // Two words alike, one gone.
    assert_eq!(found(&[10, 10, 20], &[10, 20]), (vec![1], vec![]));
  }

  #[test]
  fn tells_where_words_are_gone_from() {
    // "aa bb" over "cc".
    let word = |x0: usize, line: (usize, usize)| Place {
      area: area(x0, x0 + 20, line.0, line.1),
      line,
    };
    let head = [word(10, (0, 16)), word(36, (0, 16)), word(10, (20, 36))];
    let found = |positions: &[usize], added: &[usize]| {
      let found = cuts(positions.iter().copied(), added, &head, 100);
      found.iter().map(Area::of).collect::<Vec<_>>()
    };
    // Between two words, however many are gone.
    assert_eq!(found(&[1, 1], &[]), [area(30, 36, 0, 16)]);
    // At the start, at the end of a line, at the end.
    assert_eq!(
      found(&[0, 2, 3], &[]),
      [
        area(6, 10, 0, 16),
        area(56, 60, 0, 16),
        area(30, 34, 20, 36)
      ]
    );
    // Against the edge of the image.
    let edge = cuts([2].into_iter(), &[], &head, 56);
    assert_eq!(edge, [area(55, 56, 0, 16).rect()]);
    let word_at_start = [word(0, (0, 16))];
    let edge = cuts([0].into_iter(), &[], &word_at_start, 100);
    assert_eq!(edge, [area(0, 1, 0, 16).rect()]);
    // Between two columns, next to the first rather than across.
    let columns = [word(10, (0, 16)), word(80, (0, 16))];
    let apart = cuts([1].into_iter(), &[], &columns, 100);
    assert_eq!(apart, [area(30, 34, 0, 16).rect()]);
    // Replaced: the new word says it.
    assert_eq!(found(&[1, 2], &[1]), []);
    assert_eq!(cuts([0].into_iter(), &[], &[], 100), []);
  }

  #[test]
  fn joins_changes_that_share_a_line() {
    let change = |hidden: Area, added: Area| WordChange {
      hidden: vec![hidden.rect()],
      removed: vec![],
      added: vec![added.rect()],
      cut: vec![],
    };
    let joined = join_shared_lines(vec![
      change(area(0, 60, 0, 10), area(0, 20, 0, 10)),
      change(area(200, 260, 0, 10), area(200, 220, 0, 10)),
      // Meets the first one, and found the same word anew.
      change(area(10, 120, 0, 10), area(0, 20, 0, 10)),
    ]);
    assert_eq!(
      joined,
      [
        change(area(200, 260, 0, 10), area(200, 220, 0, 10)),
        change(area(0, 120, 0, 10), area(0, 20, 0, 10)),
      ]
    );
  }

  #[test]
  fn ink_may_move_by_a_pixel_but_not_come_or_go() {
    let row = |ink: &[i32]| Plane::new(ink.len(), 1, |x, _| ink[x]);
    let same = |a: &[i32], b: &[i32]| {
      let (a, b) = (row(a), row(b));
      carried(a.row(0), b.row(0), 80) && carried(b.row(0), a.row(0), 80)
    };
    // A stem on one pixel, across two, or on the next one.
    assert!(same(&[0, 200, 0, 0], &[0, 110, 110, 0]));
    assert!(same(&[0, 200, 0, 0], &[0, 0, 200, 0]));
    assert!(!same(&[0, 200, 0, 0], &[0, 0, 0, 200]));
    // One pixel wide, and only on one side.
    assert!(!same(&[200, 0, 0, 0, 0], &[200, 0, 0, 0, 200]));
    assert!(!same(&[200, 0, 200, 0, 0], &[200, 0, 0, 0, 0]));
    // At either end of words a pixel apart.
    assert!(same(&[200, 0, 0, 200], &[200, 0, 0, 110, 110]));
    // Long enough for the sums to wrap.
    let long = [255; 400];
    assert!(same(&long, &long));
    assert!(!same(&long, &[[255; 200], [0; 200]].concat()));
    // A row only one of the words has.
    let (some, faint) = (row(&[0, 200, 0]), row(&[0, 60, 0]));
    assert!(!carried(some.row(0), some.row(1), 80));
    assert!(carried(faint.row(0), faint.row(-1), 80));
  }

  #[test]
  fn gives_up_on_texts_too_long_to_compare() {
    let (base, head) = (text(&[10; 600]), text(&[40; 600]));
    assert!(unmatched(&base, &head, &mut 250_000).is_none());
  }
}
