//! Telling which words of a text changed.
//!
//! Change one word of a paragraph and every word after it moves, some of them
//! to the next line: the mask marks the rest of the paragraph, the old text
//! and the new one over each other, and nobody can read either. This module
//! compares the two images word by word instead, the way a text diff does, and
//! reports the words that are gone and those that are new.
//!
//! Nothing here reads text. A word is ink between two gaps, and two words are
//! the same when one drawn over the other covers it. It goes like this:
//!
//! 1. What is left of the mask once movement is set aside is grouped into
//!    blocks, near enough to be the lines of one paragraph.
//! 2. In each image, the block is cut into lines, at the rows without ink, and
//!    each line into words, at the gaps wider than those between letters. The
//!    background is the colour most of the block has: without one, the block
//!    is a picture, not text.
//! 3. The words of the two images are matched in reading order, keeping as
//!    many as can be. What is left on one side is gone, on the other new.
//!
//! A block is only reported when one of its words changed, and only the lines
//! its words are on are taken out of the mask. A background of another colour,
//! a border, a photo, text that moved without a word of it changing: the mask
//! shows those better, and keeps doing so.

use crate::delta::{max_delta, within};
use crate::mask::{Mask, Rect};
use crate::shift::{Input, ShiftReport};
use crate::view::View;

/// Side of the cells the mask is grouped by.
const CELL: usize = 8;
/// Cells without a difference between two that still belong to one block:
/// the lines of a paragraph are further apart than its words.
const BLOCK_GAP: usize = 3;
/// Widest gap between two lines of one text.
const MAX_LINE_GAP: usize = 64;
/// Most blocks to look into. Past it, the page was redrawn.
const MAX_BLOCKS: usize = 200;
/// How far around a block the words it cuts through are followed.
const MARGIN: usize = 160;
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
/// Ink that may be missing over three pixels, in pixels of solid ink, for two
/// words to be the same drawn at different fractions of a pixel.
const SAME_WORD: f32 = 1.1;
/// Share of its ink a word may gain or lose, rendered anew: more is another
/// colour, or another weight.
const SAME_INK: f32 = 0.1;
/// Most pairs of words compared in a block.
const MAX_PAIRS: usize = 250_000;
/// Share of the differing pixels of a block that words may leave out: past
/// it, the block is something else with a word or two in it.
const UNEXPLAINED: f64 = 0.5;

/// A text of which some words changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordChange {
  /// Where the mask marks this text, line by line: leave these areas out of
  /// it and mark the words instead. In the mask of the alignment when there
  /// is one, in the comparison's otherwise. No two of them overlap, in this
  /// change or between changes.
  pub hidden: Vec<Rect>,
  /// Words of the base image the head image no longer has.
  pub removed: Vec<Rect>,
  /// Words of the head image the base image did not have.
  pub added: Vec<Rect>,
  /// Where `removed` words were in the head image, when none took their
  /// place: the space between the words now on either side of it, or the one
  /// next to the only of them on its line.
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
  mask: &'a Mask,
  base: Rows,
  head: Rows,
  /// Areas of the mask that are only movement.
  hidden: &'a [Rect],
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
  /// Columns of `x0..x1` where the images differ in row `y`, movement left
  /// out.
  fn differing(&self, y: usize, x0: usize, x1: usize) -> impl Iterator<Item = usize> + '_ {
    let row = self.mask.row(y);
    (x0 / 8..x1.div_ceil(8))
      .filter(|&index| row[index] != 0)
      .flat_map(move |index| {
        (0..8)
          .filter(move |bit| row[index] & (0x80 >> bit) != 0)
          .map(move |bit| index * 8 + bit)
      })
      .filter(move |&x| x >= x0 && x < x1 && !self.hidden.iter().any(|rect| holds(rect, x, y)))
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
          if self.mask.row(y).iter().any(|&byte| byte != 0) {
            self
              .differing(y, 0, width)
              .for_each(|x| row[x / CELL] = true);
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
/// its letters, the further apart its lines.
fn paragraphs(blocks: Vec<Area>) -> Vec<Vec<Area>> {
  let height = |area: &Area| area.y1 - area.y0;
  let follows = |above: &Area, below: &Area| {
    let most = height(above).min(height(below)).min(MAX_LINE_GAP);
    let across = above
      .x0
      .max(below.x0)
      .saturating_sub(above.x1.min(below.x1));
    // On one line, as the items of a menu are, or one line down.
    let beside = (above.y0, above.y1) == (below.y0, below.y1) && height(above) <= MAX_LINE_GAP;
    let under = below.y0 + CELL >= above.y1 && below.y0.saturating_sub(above.y1) <= most;
    (beside || under) && across < 2 * MAX_LINE_GAP
  };
  let mut paragraphs: Vec<Vec<Area>> = Vec::new();
  for block in blocks {
    let found = paragraphs
      .iter_mut()
      .find(|paragraph| paragraph.iter().any(|above| follows(above, &block)));
    match found {
      Some(paragraph) => paragraph.push(block),
      None => paragraphs.push(vec![block]),
    }
  }
  paragraphs
}

/// Mark the cells where row `y` of `view` is not plain.
fn ink_cells(view: View, y: usize, cells: &mut [bool]) {
  for x in 1..view.width {
    if view.at(x, y) != view.at(x - 1, y) {
      cells[x / CELL] = true;
    }
  }
}

fn merge_overlapping(mut areas: Vec<Area>) -> Vec<Area> {
  let mut index = 0;
  while index < areas.len() {
    match (index + 1..areas.len()).find(|&other| areas[index].overlaps(&areas[other])) {
      Some(other) => {
        let other = areas.swap_remove(other);
        areas[index] = areas[index].union(&other);
        // It may now reach areas it was clear of, before as well as after.
        index = 0;
      }
      None => index += 1,
    }
  }
  areas.sort_by_key(|area| (area.y0, area.x0));
  areas
}

/// The colour most of an area has, or a shade of it, when one does.
fn background(view: View, area: Area) -> Option<u32> {
  let mut counts: std::collections::HashMap<u32, usize> = Default::default();
  for y in area.y0..area.y1 {
    let mut run = (view.at(area.x0, y), 0);
    for x in area.x0..area.x1 {
      let pixel = view.at(x, y);
      if pixel != run.0 {
        *counts.entry(run.0).or_default() += run.1;
        run = (pixel, 0);
      }
      run.1 += 1;
    }
    *counts.entry(run.0).or_default() += run.1;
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

/// The ink around a block in one image.
struct Ink<'a> {
  view: View<'a>,
  background: u32,
  /// The block, and the part of the image it was looked for in.
  block: Area,
  around: Area,
  ink: Vec<bool>,
}

impl<'a> Ink<'a> {
  fn new(view: View<'a>, block: Area) -> Option<Self> {
    let (width, height) = view.image_size();
    // A letter or two leave little background in their own cells.
    let background = background(
      view,
      Area {
        x0: block.x0.saturating_sub(CELL),
        x1: (block.x1 + CELL).min(width),
        y0: block.y0.saturating_sub(CELL),
        y1: (block.y1 + CELL).min(height),
      },
    )?;
    let around = Area {
      x0: block.x0.saturating_sub(MARGIN),
      x1: (block.x1 + MARGIN).min(width),
      y0: block.y0.saturating_sub(MAX_LINE / 2),
      y1: (block.y1 + MAX_LINE / 2).min(height),
    };
    let max_delta = max_delta(INK);
    let columns = around.x1.checked_sub(around.x0)?;
    let mut ink = Vec::with_capacity(columns * (around.y1 - around.y0));
    for y in around.y0..around.y1 {
      ink.extend((around.x0..around.x1).map(|x| !within(view.at(x, y), background, max_delta)));
    }
    let mut ink = Self {
      view,
      background,
      block,
      around,
      ink,
    };
    ink.drop_faint();
    ink.drop_rules();
    Some(ink)
  }

  fn at(&self, x: usize, y: usize) -> bool {
    let around = &self.around;
    self.ink[(y - around.y0) * (around.x1 - around.x0) + x - around.x0]
  }

  /// Leave out what is faint next to the text of the block.
  fn drop_faint(&mut self) {
    let Area { x0, y0, .. } = self.around;
    let columns = self.around.x1 - x0;
    let strengths: Vec<f32> = (0..self.ink.len())
      .map(|cell| {
        if self.ink[cell] {
          self.strength(x0 + cell % columns, y0 + cell / columns)
        } else {
          0.0
        }
      })
      .collect();
    let (block, mut strongest) = (self.block, 0.0f32);
    for y in block.y0..block.y1 {
      let row = (y - y0) * columns;
      let row = &strengths[row + block.x0 - x0..row + block.x1 - x0];
      strongest = row.iter().copied().fold(strongest, f32::max);
    }
    for (ink, strength) in self.ink.iter_mut().zip(strengths) {
      *ink = *ink && strength >= FAINT * strongest;
    }
  }

  /// Leave out the long runs of one colour: an underline joins the words
  /// above it, and the border of a card its lines.
  fn drop_rules(&mut self) {
    let around = self.around;
    let columns = around.x1 - around.x0;
    let mut rules = Vec::new();
    // For each column, the colour of the last row, the width of what has it
    // there, none when that is no ink, and the row both started at.
    let mut down: Vec<(u32, usize, usize)> = vec![(0, 0, 0); columns];
    let mut drop_column = |x: usize, width: usize, (start, end): (usize, usize)| {
      if width > 0 && end - start >= RULE_HEIGHT.max(width * RULE_SLENDER) {
        rules.extend((start..end).map(|y| y * columns + x));
      }
    };
    let mut across = Vec::new();
    let rows = around.y1 - around.y0;
    for y in 0..rows {
      let row = self
        .view
        .row(around.y0 + y, around.x0, around.x1 - 1)
        .pixels;
      let ink = &self.ink[y * columns..][..columns];
      let mut x = 0;
      while x < columns {
        let pixel = row[x];
        let mut end = x + 1;
        while end < columns && row[end] == pixel {
          end += 1;
        }
        if ink[x] && end - x >= RULE_WIDTH {
          across.extend((x..end).map(|x| y * columns + x));
        }
        let width = if ink[x] { end - x } else { 0 };
        for (x, run) in (x..end).zip(&mut down[x..end]) {
          if (run.0, run.1) != (pixel, width) {
            drop_column(x, run.1, (run.2, y));
            *run = (pixel, width, y);
          }
        }
        x = end;
      }
    }
    for (x, &(_, width, start)) in down.iter().enumerate() {
      drop_column(x, width, (start, rows));
    }
    for cell in rules.into_iter().chain(across) {
      self.ink[cell] = false;
    }
  }

  /// How strong the ink of a pixel is, from 0 to 1.
  fn strength(&self, x: usize, y: usize) -> f32 {
    contrast(self.view.at(x, y), self.background) as f32 / 255.0
  }

  /// The lines of the block: rows with ink in its columns, between rows
  /// without.
  fn lines(&self) -> Option<Vec<Line>> {
    let has_ink =
      |y: usize| (self.block.x0..self.block.x1.min(self.around.x1)).any(|x| self.at(x, y));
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
    Some(
      bands
        .into_iter()
        .filter(|(y0, y1)| (y1 - y0) as f32 >= SPECK * middle as f32)
        .map(|(y0, y1)| self.line(y0, y1))
        .collect(),
    )
  }

  fn line(&self, y0: usize, y1: usize) -> Line {
    let columns: Vec<bool> = (self.around.x0..self.around.x1)
      .map(|x| (y0..y1).any(|y| self.at(x, y)))
      .collect();
    let strongest = |x: usize| {
      (y0..y1)
        .filter(|&y| self.at(x, y))
        .map(|y| self.strength(x, y))
        .fold(0.0, f32::max)
    };
    let mut letters: Vec<Letters> = Vec::new();
    for (x, _) in columns.iter().enumerate().filter(|(_, &ink)| ink) {
      let x = self.around.x0 + x;
      match letters.last_mut() {
        Some(last) if last.x1 == x => last.x1 = x + 1,
        _ => letters.push(Letters {
          x0: x,
          x1: x + 1,
          free: (0.0, 0.0),
        }),
      }
    }
    let solid = letters
      .iter()
      .flat_map(|letters| letters.x0..letters.x1)
      .map(strongest)
      .fold(0.0, f32::max);
    for letters in &mut letters {
      letters.free = (
        1.0 - strongest(letters.x0) / solid,
        1.0 - strongest(letters.x1 - 1) / solid,
      );
    }
    Line { y0, y1, letters }
  }

  /// The words of `line` the block reaches, cut at gaps over `gap`.
  fn words(&self, line: &Line, gap: f32) -> Vec<Word> {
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
        let has_ink = |y: &usize| (x0..x1).any(|x| self.at(x, *y));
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
      .map(|area| Word::new(self, area, (y0, y1)))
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

/// A word of one image.
struct Word {
  area: Area,
  /// Rows of the line it is on: words are marked at one height along it.
  line: (usize, usize),
  /// Ink of every three pixels in a row, for each pixel of the word and two
  /// on either side: where a letter sits within a pixel barely changes it.
  ink: Vec<[i32; 3]>,
  /// Strongest ink of a pixel.
  solid: i32,
  /// All of its ink, channel by channel: how bold it is, and its colour.
  total: [i64; 3],
}

/// Columns of `Word::ink` on either side of the word.
const PAD: usize = 2;

impl Word {
  fn new(source: &Ink, area: Area, line: (usize, usize)) -> Self {
    let stride = area.x1 - area.x0 + 2 * PAD;
    let mut ink = Vec::with_capacity(stride * (area.y1 - area.y0));
    let mut solid = 1;
    let mut total = [0; 3];
    let mut row = vec![[0; 3]; stride];
    for y in area.y0..area.y1 {
      // What is next to the word is another word.
      for (x, pixel) in (area.x0..area.x1).zip(&mut row[PAD..]) {
        *pixel = ink_of(source.view.at(x, y), source.background);
        solid = solid.max(pixel.iter().map(|channel| channel.abs()).max().unwrap_or(0));
        for (total, &channel) in total.iter_mut().zip(pixel.iter()) {
          *total += i64::from(channel);
        }
      }
      ink.extend((0..stride).map(|x| {
        let around = &row[x.saturating_sub(1)..(x + 2).min(stride)];
        [0, 1, 2].map(|channel| around.iter().map(|pixel| pixel[channel]).sum())
      }));
    }
    Self {
      area,
      line,
      ink,
      solid,
      total,
    }
  }

  fn size(&self) -> (usize, usize) {
    let area = &self.area;
    (area.x1 - area.x0, area.y1 - area.y0)
  }

  /// How far the two words are from being the same: the most ink missing
  /// over three pixels in a row, in pixels of solid ink, where the two are
  /// best laid over each other. Infinite when their sizes differ.
  fn distance(&self, other: &Word) -> f32 {
    let ((width, height), (other_width, other_height)) = (self.size(), other.size());
    if width.abs_diff(other_width) > 1 || height.abs_diff(other_height) > 1 {
      return f32::INFINITY;
    }
    let solid = self.solid.max(other.solid);
    let mut best = i32::MAX;
    for dy in [0, -1, 1] {
      for dx in [0, -1, 1] {
        best = best.min(self.missing(other, dx, dy, best));
      }
    }
    best as f32 / solid as f32
  }

  /// The most ink missing with `other` moved by `dx` and `dy`, or more than
  /// `limit`.
  fn missing(&self, other: &Word, dx: isize, dy: isize, limit: i32) -> i32 {
    let ((width, height), (other_width, other_height)) = (self.size(), other.size());
    let at = |word: &Word, width: usize, height: usize, x: isize, y: isize| {
      let stride = width + 2 * PAD;
      let x = x + PAD as isize;
      if y < 0 || y >= height as isize || x < 0 || x >= stride as isize {
        return [0; 3];
      }
      word.ink[y as usize * stride + x as usize]
    };
    let mut worst = 0;
    for y in -1..=height.max(other_height) as isize {
      for x in -2..width.max(other_width) as isize + 2 {
        let a = at(self, width, height, x, y);
        let b = at(other, other_width, other_height, x - dx, y - dy);
        for channel in 0..3 {
          worst = worst.max((a[channel] - b[channel]).abs());
        }
      }
      if worst >= limit {
        return worst;
      }
    }
    worst
  }

  /// How much more ink one of the two words has than the other, in the
  /// channel where they differ the most, as a share of the ink they have.
  fn fading(&self, other: &Word) -> f32 {
    let channels = || self.total.iter().zip(&other.total);
    let most = channels().map(|(a, b)| a.abs().max(b.abs())).max();
    let apart = channels().map(|(a, b)| (a - b).abs()).max();
    apart.unwrap_or(0) as f32 / most.unwrap_or(0).max(1) as f32
  }

  fn same(&self, other: &Word) -> bool {
    self.distance(other) <= SAME_WORD && self.fading(other) <= SAME_INK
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
fn unmatched(base: &[Word], head: &[Word]) -> Option<(Vec<Gone>, Vec<usize>)> {
  let shared =
    |a: &mut dyn Iterator<Item = (&Word, &Word)>| a.take_while(|(a, b)| a.same(b)).count();
  let start = shared(&mut base.iter().zip(head));
  let end = shared(&mut base[start..].iter().rev().zip(head[start..].iter().rev()));
  let (base, head) = (
    &base[start..base.len() - end],
    &head[start..head.len() - end],
  );
  let (rows, columns) = (base.len(), head.len());
  if rows * columns > MAX_PAIRS {
    return None;
  }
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

/// Whether what differs in a block is for the most part on its lines.
fn explains(page: &Page, block: Area, lines: &[Area]) -> bool {
  let (mut total, mut explained) = (0u64, 0u64);
  for y in block.y0..block.y1 {
    total += page.differing(y, block.x0, block.x1).count() as u64;
    for line in lines.iter().filter(|line| (line.y0..line.y1).contains(&y)) {
      let (x0, x1) = (line.x0.max(block.x0), line.x1.min(block.x1));
      explained += page.differing(y, x0, x1.max(x0)).count() as u64;
    }
  }
  (total - explained) as f64 <= UNEXPLAINED * total as f64
}

/// Read one block as text, when it is.
fn read_block(
  page: &Page,
  base: View,
  head: View,
  block: Area,
  moved: &Moved,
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
  let base_ink = Ink::new(base, cut(base, side(&page.base)?)?)?;
  let head_ink = Ink::new(head, cut(head, side(&page.head)?)?)?;
  if !within(base_ink.background, head_ink.background, max_delta(0.02)) {
    return None;
  }
  let (base_lines, head_lines) = (base_ink.lines()?, head_ink.lines()?);
  let gap = word_gap(&base_lines.iter().chain(&head_lines).collect::<Vec<_>>());
  let words = |ink: &Ink, lines: &[Line]| -> Vec<Word> {
    lines.iter().flat_map(|line| ink.words(line, gap)).collect()
  };
  let mut base_words = words(&base_ink, &base_lines);
  let mut head_words = words(&head_ink, &head_lines);
  let width = page.mask.width() as usize;
  let mut lines = marked(&base_words, &page.base, block, width);
  lines.extend(marked(&head_words, &page.head, block, width));
  let lines = merge_overlapping(lines);
  if !explains(page, block, &lines) {
    return None;
  }
  // What moved is accounted for already, and is no part of this text.
  let stayed = |word: &Word, moved: &[Rect]| {
    let (x, y) = (
      (word.area.x0 + word.area.x1) / 2,
      (word.area.y0 + word.area.y1) / 2,
    );
    !moved.iter().any(|rect| holds(rect, x, y))
  };
  base_words.retain(|word| stayed(word, &moved.base));
  head_words.retain(|word| stayed(word, &moved.head));
  let (removed, added) = unmatched(&base_words, &head_words)?;

  // A word whose pixels are all where they were has not changed, whatever
  // it was matched with.
  let differs = |word: &Word, rows: &Rows| {
    (block.y0..block.y1).any(|y| match rows.0[y] {
      Some(source) if (word.area.y0..word.area.y1).contains(&source) => {
        let alone = page.base.0[y].is_none() || page.head.0[y].is_none();
        alone
          || page
            .differing(y, word.area.x0, word.area.x1)
            .next()
            .is_some()
      }
      _ => false,
    })
  };
  // Words in a row are one change.
  let pick = |words: &[Word], indices: &[usize], rows: &Rows| -> Vec<Rect> {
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
      .filter(|&&(index, _)| differs(&base_words[index], &page.base))
      .map(|&(_, before)| before),
    &added,
    &head_words,
  );
  let removed: Vec<usize> = removed.iter().map(|&(index, _)| index).collect();
  let removed = pick(&base_words, &removed, &page.base);
  let added = pick(&head_words, &added, &page.head);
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
/// `positions`, unless one of the `added` words is there instead.
fn cuts(positions: impl Iterator<Item = usize>, added: &[usize], head: &[Word]) -> Vec<Rect> {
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
    let area = match (before, after) {
      (Some(before), Some(after))
        if before.line == after.line && before.area.x1 < after.area.x0 =>
      {
        (before.area.x1, after.area.x0, before.line)
      }
      (Some(before), _) => {
        let x = before.area.x1;
        (x, x + space(before.line), before.line)
      }
      (None, Some(after)) => {
        let x = after.area.x0;
        (x.saturating_sub(space(after.line)), x, after.line)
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
/// line.
fn marked(words: &[Word], rows: &Rows, block: Area, width: usize) -> Vec<Area> {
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
  lines
    .into_iter()
    .filter_map(|line| {
      let inside = |y: &usize| rows.0[*y].is_some_and(|y| (line.y0..line.y1).contains(&y));
      let start = block.y0.saturating_sub(MAX_LINE);
      let end = (block.y1 + MAX_LINE).min(rows.0.len());
      let y0 = (start..end).find(inside)?;
      let y1 = (y0..end).rfind(inside)? + 1;
      // With the pixel around a letter that rendering it anew may reach.
      Some(Area {
        x0: line.x0.saturating_sub(1),
        x1: (line.x1 + 1).min(width),
        y0: y0.saturating_sub(1),
        y1: (y1 + 1).min(rows.0.len()),
      })
    })
    .collect()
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
        mask: &alignment.mask,
        base: rows(&alignment.base),
        head: rows(&alignment.head),
        hidden: &[],
      }
    }
    None => Page {
      mask: input.mask,
      base: in_place(&input.base),
      head: in_place(&input.head),
      hidden: report.map_or(&[], |report| &report.hidden),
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
  if blocks.len() > MAX_BLOCKS {
    return Vec::new();
  }
  let read = |block: Area| read_block(&page, input.base, input.head, block, &moved);
  let changes: Vec<WordChange> = paragraphs(blocks)
    .into_iter()
    .flat_map(|paragraph| {
      let whole = paragraph
        .iter()
        .copied()
        .reduce(|a, b| a.union(&b))
        .and_then(read);
      match whole {
        Some(change) => vec![change],
        // Not one text, but some of it may be.
        None if paragraph.len() > 1 => paragraph.into_iter().filter_map(read).collect(),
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
    assert_eq!(paragraphs(heading.clone()), [heading]);
    // The items of a menu.
    let menu = vec![area(0, 40, 0, 16), area(64, 120, 0, 16)];
    assert_eq!(paragraphs(menu.clone()), [menu]);
    // Columns apart, and lines further apart than they are tall.
    for (a, b) in [
      (area(0, 200, 0, 80), area(232, 400, 16, 96)),
      (area(0, 200, 0, 16), area(0, 200, 48, 64)),
    ] {
      assert_eq!(paragraphs(vec![a, b]), [vec![a], vec![b]]);
    }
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
      area: area(0, width, 0, 1),
      line: (0, 1),
      ink: vec![[300; 3]; width + 2 * PAD],
      solid: 100,
      total: [100 * width as i64; 3],
    };
    widths.iter().map(word).collect()
  }

  #[test]
  fn matches_words_in_reading_order() {
    let found = |base: &[usize], head: &[usize]| {
      let (removed, added) = unmatched(&text(base), &text(head)).unwrap();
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
    let word = |x0: usize, line: (usize, usize)| Word {
      area: area(x0, x0 + 20, line.0, line.1),
      line,
      ink: vec![],
      solid: 0,
      total: [0; 3],
    };
    let head = [word(10, (0, 16)), word(36, (0, 16)), word(10, (20, 36))];
    let found = |positions: &[usize], added: &[usize]| {
      let found = cuts(positions.iter().copied(), added, &head);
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
    // Replaced: the new word says it.
    assert_eq!(found(&[1, 2], &[1]), []);
    assert_eq!(cuts([0].into_iter(), &[], &[]), []);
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
  fn gives_up_on_texts_too_long_to_compare() {
    let (base, head) = (text(&[10; 600]), text(&[40; 600]));
    assert!(unmatched(&base, &head).is_none());
  }
}
