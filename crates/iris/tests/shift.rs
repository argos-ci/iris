//! Layout shifts on synthetic pages: rows of "text" that can be inserted,
//! removed and moved, so each scenario knows exactly what moved where.

mod support;

use iris::{
  compare, AlignedRows, Antialiasing, Comparison, Image, Mask, Options, Rect, ShiftSegment,
};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const INK: [u8; 4] = [20, 24, 40, 255];

type Row = Vec<[u8; 4]>;

/// One line of fake text: twelve rows of glyph-like marks, six of leading.
/// Lines differ by `seed`, so no two look alike.
fn text_line(width: usize, seed: u64) -> Vec<Row> {
  (0..18u64)
    .map(|y| {
      (0..width as u64)
        .map(|x| {
          let mark = (seed.wrapping_mul(0x9e3779b97f4a7c15)
            ^ (x / 3).wrapping_mul(0xc2b2ae3d27d4eb4f)
            ^ y.wrapping_mul(0x165667b19e3779f9))
          .wrapping_mul(0xff51afd7ed558ccd)
            >> 61;
          if y < 12 && mark < 3 {
            INK
          } else {
            WHITE
          }
        })
        .collect()
    })
    .collect()
}

fn text(width: usize, lines: std::ops::Range<u64>) -> Vec<Row> {
  lines.flat_map(|seed| text_line(width, seed)).collect()
}

fn block(width: usize, height: usize, color: [u8; 4]) -> Vec<Row> {
  vec![vec![color; width]; height]
}

fn page(rows: &[Row]) -> Image {
  let flat: Vec<u8> = rows.iter().flatten().flatten().copied().collect();
  Image::from_rgba8(rows[0].len() as u32, rows.len() as u32, &flat).unwrap()
}

/// Put `left` and `right` side by side, `gutter` white columns apart.
fn beside(left: &[Row], gutter: usize, right: &[Row]) -> Vec<Row> {
  left
    .iter()
    .zip(right)
    .map(|(left, right)| {
      let mut row = left.clone();
      row.extend(std::iter::repeat_n(WHITE, gutter));
      row.extend_from_slice(right);
      row
    })
    .collect()
}

fn diff(base: &[Row], head: &[Row]) -> Comparison {
  let options = Options {
    alignment: true,
    ..Options::default()
  };
  compare(&page(base), &page(head), &options).unwrap()
}

fn segment(x: u32, width: u32, base_y: u32, head_y: u32, height: u32) -> ShiftSegment {
  ShiftSegment {
    x,
    width,
    base_y,
    head_y,
    height,
    dx: 0,
  }
}

fn band(x: u32, y: u32, width: u32, height: u32) -> Rect {
  Rect {
    x,
    y,
    width,
    height,
  }
}

#[test]
fn an_inserted_block_pushes_the_page_down() {
  let width = 200;
  let base = text(width, 0..20);
  let mut head = base.clone();
  // A 30 px banner after the fifth line.
  head.splice(90..90, block(width, 30, [200, 30, 30, 255]));

  let result = diff(&base, &head);
  let shift = result.shift.expect("a shift");

  // Fifteen lines moved down by thirty rows; the leading above the banner did
  // not change, so the difference starts at the banner.
  assert_eq!(shift.segments, [segment(0, 200, 90, 120, 270)]);
  assert_eq!(shift.segments[0].dy(), 30);
  assert_eq!(shift.inserted, [band(0, 90, 200, 30)]);
  assert_eq!(shift.removed, []);

  // Almost all of the diff is movement: what is left is the banner.
  let banner = 30 * 200;
  assert_eq!(result.diff_pixels - shift.shifted_pixels, banner);
  assert!(
    shift.shifted_pixels > 3 * banner,
    "{}",
    shift.shifted_pixels
  );
}

#[test]
fn a_removed_block_pulls_the_page_up() {
  let width = 160;
  let base = text(width, 0..16);
  let mut head = base.clone();
  // The third and fourth lines go.
  head.drain(36..72);

  let result = diff(&base, &head);
  let shift = result.shift.expect("a shift");

  assert_eq!((result.width, result.height), (160, 288));
  assert_eq!(shift.segments, [segment(0, 160, 72, 36, 216)]);
  assert_eq!(shift.segments[0].dy(), -36);
  assert_eq!(shift.inserted, []);
  // What was removed is reported where it used to be.
  assert_eq!(shift.removed, [band(0, 36, 160, 36)]);
  assert!(shift.shifted_pixels < result.diff_pixels);
  assert!(shift.shifted_pixels * 10 > result.diff_pixels * 8);
}

#[test]
fn a_sidebar_that_stays_put_does_not_hide_the_shift() {
  // 60 px of navigation that does not move, a 40 px gutter, then content
  // that does.
  let sidebar = text(60, 100..112);
  let content = text(200, 0..12);
  let mut moved = content.clone();
  moved.splice(54..54, block(200, 24, [30, 90, 200, 255]));
  moved.truncate(content.len());

  let base = beside(&sidebar, 40, &content);
  let head = beside(&sidebar, 40, &moved);
  let shift = diff(&base, &head).shift.expect("a shift");

  // The strip is the content column only.
  assert_eq!(shift.segments, [segment(100, 200, 54, 78, 138)]);
  assert_eq!(shift.inserted, [band(100, 54, 200, 24)]);
}

#[test]
fn a_change_inside_moved_content_stands_out() {
  let width = 180;
  let base = text(width, 0..14);
  let mut head = base.clone();
  // The page moves down twelve rows, and the ninth line is reworded.
  head.splice(144..162, text_line(width, 999));
  head.splice(36..36, block(width, 12, [240, 200, 40, 255]));

  let shift = diff(&base, &head).shift.expect("a shift");
  assert_eq!(
    shift.segments,
    [
      segment(0, 180, 36, 48, 108),
      // The reworded line splits the block; its leading still lines up.
      segment(0, 180, 156, 168, 96),
    ]
  );
  assert!(shift.segments.iter().all(|segment| segment.dy() == 12));
  // The banner, then the twelve glyph rows of the new line.
  assert_eq!(
    shift.inserted,
    [band(0, 36, 180, 12), band(0, 156, 180, 12)]
  );
  assert_eq!(shift.removed, [band(0, 144, 180, 12)]);
}

#[test]
fn a_change_in_place_is_not_a_shift() {
  let width = 150;
  let base = text(width, 0..10);
  let mut head = base.clone();
  // Three lines reworded where they stand.
  head.splice(54..108, text(width, 500..503));

  let result = diff(&base, &head);
  assert!(result.score > 0.0);
  assert_eq!(result.shift, None);
}

#[test]
fn a_recolour_is_not_a_shift() {
  let base = [
    block(120, 40, WHITE),
    block(120, 60, [30, 90, 200, 255]),
    block(120, 40, WHITE),
  ]
  .concat();
  let head = [
    block(120, 40, WHITE),
    block(120, 60, [200, 60, 30, 255]),
    block(120, 40, WHITE),
  ]
  .concat();
  let result = diff(&base, &head);
  assert!(result.score > 0.0);
  assert_eq!(result.shift, None);
}

#[test]
fn flat_areas_alone_cannot_anchor_a_shift() {
  // A solid block moves down. Every row of it is one colour: there is
  // nothing to tell "moved" from "resized", so nothing is claimed.
  let base = [
    block(100, 20, WHITE),
    block(100, 30, INK),
    block(100, 70, WHITE),
  ]
  .concat();
  let head = [
    block(100, 40, WHITE),
    block(100, 30, INK),
    block(100, 50, WHITE),
  ]
  .concat();
  let result = diff(&base, &head);
  assert!(result.score > 0.0);
  assert_eq!(result.shift, None);
}

#[test]
fn a_couple_of_matching_rows_are_a_coincidence() {
  let width = 140;
  let base = text(width, 0..8);
  let mut head = base.clone();
  // Three rows of the second line reappear lower down, in a reworded line.
  let borrowed: Vec<Row> = base[20..23].to_vec();
  head.splice(90..108, text_line(width, 777));
  head.splice(94..97, borrowed);

  let result = diff(&base, &head);
  assert!(result.score > 0.0);
  assert_eq!(result.shift, None);
}

#[test]
fn shift_detection_can_be_turned_off() {
  let base = text(120, 0..10);
  let mut head = base.clone();
  head.splice(36..36, block(120, 20, INK));
  let options = Options {
    shifts: false,
    ..Options::default()
  };
  let result = compare(&page(&base), &page(&head), &options).unwrap();
  assert!(result.score > 0.0);
  assert_eq!(result.shift, None);
}

#[test]
fn the_minimum_shift_height_is_configurable() {
  let base = text(120, 0..6);
  let mut head = base.clone();
  head.splice(36..36, block(120, 20, INK));
  let options = Options {
    // Taller than anything on this page.
    min_shift_rows: 500,
    ..Options::default()
  };
  let result = compare(&page(&base), &page(&head), &options).unwrap();
  assert_eq!(result.shift, None);
}

const BANNER: [u8; 4] = [200, 30, 30, 255];

#[test]
fn content_moved_by_a_fraction_of_a_row_is_one_shift() {
  // A banner 23.5 rows tall: the browser snaps the lines below it 23 or 24
  // rows down, each on its own. The first seven land 23 rows down, the rest
  // 24, with a row of leading more between the two.
  let width = 200;
  let base = text(width, 0..20);
  let head = [
    &base[..90],
    &block(width, 23, BANNER),
    &base[90..216],
    &block(width, 1, WHITE),
    &base[216..],
  ]
  .concat();

  // Whichever detector leaves noise out of the mask.
  for antialiasing in [
    Antialiasing::Off,
    Antialiasing::Classic,
    Antialiasing::Subpixel,
  ] {
    let options = Options {
      antialiasing,
      ..Options::default()
    };
    let result = compare(&page(&base), &page(&head), &options).unwrap();
    let shift = result.shift.expect("a shift");

    // One block, which moved by 23 rows and a half: no seam where the two
    // halves meet.
    assert_eq!(shift.segments.len(), 1, "{antialiasing:?}: {shift:?}");
    let segment = shift.segments[0];
    assert!([23, 24].contains(&segment.dy()), "{segment:?}");
    assert_eq!(
      (segment.head_y, segment.head_y + segment.height),
      (113, 384)
    );
    assert_eq!(shift.inserted, [band(0, 90, 200, 23)]);
    assert_eq!(shift.removed, []);
    assert_eq!(result.diff_pixels - shift.shifted_pixels, 23 * 200);
  }
}

#[test]
fn an_edge_rendered_anew_where_it_moved_to_is_noise() {
  // A rule down the page, between two columns of text, that starts at a
  // fraction of a row: where the page moved to, its first pixel is a blend
  // rather than ink. That pixel matches nothing it could have come from,
  // but it is anti-aliasing, as the mask would have it.
  let width = 160;
  let mut base = text(width, 0..12);
  for row in &mut base[100..160] {
    row[80] = INK;
  }
  let mut head = base.clone();
  head.splice(36..36, block(width, 12, BANNER));
  head[112][80] = [128, 130, 138, 255];

  let result = diff(&base, &head);
  let shift = result.shift.expect("a shift");
  assert_eq!(shift.segments, [segment(0, 160, 36, 48, 180)]);
  assert_eq!(shift.inserted, [band(0, 36, 160, 12)]);
}

#[test]
fn a_copy_of_content_still_in_place_is_inserted() {
  // The fourth line is reworded where it stands, and further down a copy
  // of the sixth line goes in, pushing the rest down. The sixth line has not
  // moved: the copy is new, not moved from it.
  let width = 160;
  let base = text(width, 0..16);
  let mut head = base.clone();
  head.splice(54..72, text_line(width, 900));
  head.splice(162..162, base[90..108].to_vec());

  let shift = diff(&base, &head).shift.expect("a shift");
  // The lines below the copy moved down, with the copy's blank leading,
  // which fits there as well as anywhere.
  assert_eq!(shift.segments, [segment(0, 160, 156, 174, 132)]);
  // The reworded line's glyphs and the copy's.
  assert_eq!(
    shift.inserted,
    [band(0, 54, 160, 12), band(0, 162, 160, 12)]
  );
  assert_eq!(shift.removed, [band(0, 54, 160, 12)]);
}

/// Rows of text over a light grey that alternates by one level from row to
/// row, the way a browser dithers a gradient: the pattern belongs to the
/// screen, so it does not move with the page. `first_row` is where the rows
/// sit on the screen.
fn dithered(rows: &[Row], first_row: usize) -> Vec<Row> {
  rows
    .iter()
    .enumerate()
    .map(|(y, row)| {
      let level = 240 + ((first_row + y) % 2) as u8;
      row
        .iter()
        .map(|&pixel| {
          if pixel == WHITE {
            [level, level, level, 255]
          } else {
            pixel
          }
        })
        .collect()
    })
    .collect()
}

#[test]
fn content_rendered_anew_where_it_moved_to_is_found() {
  // A section of text on white, then one on a dithered grey. A banner with
  // an odd number of rows pushes both down: the white section lands as it
  // was, but no row of the grey one does — its background is dithered the
  // other way round. Moving explains it all the same.
  let width = 180;
  let plain = text(width, 0..6);
  let shaded = text(width, 6..16);
  let base = [plain.clone(), dithered(&shaded, 108)].concat();
  let head = [
    &plain[..36],
    &block(width, 13, BANNER),
    &plain[36..],
    &dithered(&shaded, 121),
  ]
  .concat();

  let result = diff(&base, &head);
  let shift = result.shift.expect("a shift");
  assert_eq!(shift.segments, [segment(0, 180, 36, 49, 252)]);
  assert_eq!(shift.inserted, [band(0, 36, 180, 13)]);
  assert_eq!(shift.removed, []);
  assert_eq!(result.diff_pixels - shift.shifted_pixels, 13 * 180);
}

#[test]
fn new_content_that_looks_like_old_is_inserted() {
  // A copy of the twelfth line goes in after the third. The twelfth line
  // itself is still there, eighteen rows lower: the copy is new, however
  // alike the two are.
  let width = 160;
  let base = text(width, 0..16);
  let mut head = base.clone();
  head.splice(54..54, base[198..216].to_vec());

  let shift = diff(&base, &head).shift.expect("a shift");
  assert_eq!(shift.segments, [segment(0, 160, 54, 72, 234)]);
  // The copy's twelve rows of glyphs. Its leading is blank, as was what
  // stood there before: that stayed in place.
  assert_eq!(shift.inserted, [band(0, 54, 160, 12)]);
  assert_eq!(shift.removed, []);
}

/// Rows framed by a border down each side, as in a card.
fn framed(rows: &[Row]) -> Vec<Row> {
  rows
    .iter()
    .map(|row| {
      let mut row = row.clone();
      let last = row.len() - 1;
      (row[0], row[last]) = (INK, INK);
      row
    })
    .collect()
}

#[test]
fn rows_with_nothing_to_tell_do_not_make_a_shift() {
  // A card of three lines of text over forty blank rows. The text is
  // reworded into two lines, so the blank rows start higher. Each of them
  // equals every other one, border for border: they fit anywhere, and say
  // nothing about where they came from.
  let width = 150;
  let base = framed(&[text(width, 0..3), block(width, 40, WHITE)].concat());
  let head = framed(&[text(width, 100..102), block(width, 58, WHITE)].concat());

  let result = diff(&base, &head);
  assert!(result.score > 0.0);
  assert_eq!(result.shift, None);
}

/// The pixels of the mask a viewer still sees once the shift's hidden areas
/// are left out, as the smallest rectangle that holds them, and checks that
/// those areas do not overlap and hold `shifted_pixels` between them.
fn left_over(result: &Comparison) -> Option<Rect> {
  let shift = result.shift.as_ref().expect("a shift");
  let mask = result.mask.as_ref().expect("a mask");
  let width = mask.width();
  let mut cover = vec![0u8; (width * mask.height()) as usize];
  for rect in &shift.hidden {
    for y in rect.y..rect.y + rect.height {
      for x in rect.x..rect.x + rect.width {
        cover[(y * width + x) as usize] += 1;
      }
    }
  }
  assert!(
    cover.iter().all(|&count| count <= 1),
    "hidden areas overlap"
  );
  let left = Mask::from_fn(width, mask.height(), |x, y| {
    mask.is_set(x, y) && cover[(y * width + x) as usize] == 0
  });
  assert_eq!(mask.count() - left.count(), shift.shifted_pixels);
  left.bounds()
}

/// Whether `inner` lies inside `outer`.
fn inside(inner: Rect, outer: Rect) -> bool {
  inner.x >= outer.x
    && inner.y >= outer.y
    && inner.x + inner.width <= outer.x + outer.width
    && inner.y + inner.height <= outer.y + outer.height
}

#[test]
fn cards_that_move_apart_are_each_explained() {
  // Three cards side by side over a section of text. The first card gains a
  // line in its middle, which pushes the rest of it down, and the section
  // below with it; the other two stay where they were, over more blank
  // space. No row across the three cards matches anywhere: each card is
  // looked at on its own.
  let card = 120;
  let cards = |first: Vec<Row>, second: Vec<Row>, third: Vec<Row>| {
    beside(&beside(&first, 40, &second), 40, &third)
  };
  let width = 3 * card + 2 * 40;
  let footer = text(width, 60..66);
  let base = [
    cards(text(card, 0..10), text(card, 20..30), text(card, 40..50)),
    footer.clone(),
  ]
  .concat();
  let grown = [text(card, 0..5), text_line(card, 900), text(card, 5..10)].concat();
  let padded = |lines| [text(card, lines), block(card, 18, WHITE)].concat();
  let head = [cards(grown, padded(20..30), padded(40..50)), footer].concat();

  let result = diff(&base, &head);
  let shift = result.shift.as_ref().expect("a shift");
  // The first card's last five lines moved down with the section below.
  assert!(
    shift
      .segments
      .iter()
      .any(|segment| segment.x < card as u32 && segment.dy() == 18),
    "{:?}",
    shift.segments
  );
  // All that is left to see is the new line, in the first card.
  let left = left_over(&result).expect("a change");
  assert!(inside(left, band(0, 90, card as u32, 12)), "{left:?}");
}

#[test]
fn content_that_slid_sideways_is_a_shift() {
  // Two cards side by side; the second slides six columns right, as when
  // the first one widens. Its rows are found again, six columns along.
  let card = 120;
  let base = beside(&text(card, 0..8), 40, &text(card, 20..28));
  let base: Vec<Row> = base
    .into_iter()
    .map(|mut row| {
      row.extend([WHITE; 20]);
      row
    })
    .collect();
  let head: Vec<Row> = beside(&text(card, 0..8), 46, &text(card, 20..28))
    .into_iter()
    .map(|mut row| {
      row.extend([WHITE; 14]);
      row
    })
    .collect();

  let result = diff(&base, &head);
  let shift = result.shift.as_ref().expect("a shift");
  assert!(!shift.segments.is_empty());
  assert!(
    shift
      .segments
      .iter()
      .all(|segment| segment.dx == 6 && segment.dy() == 0),
    "{:?}",
    shift.segments
  );
  // It moved, and nothing else happened.
  assert_eq!(left_over(&result), None);
}

#[test]
fn padding_that_shrinks_is_movement() {
  // A card's text gains a line, which pushes its button down into the blank
  // space below: the card keeps its height, its padding shrinks. Neither the
  // button nor the padding changed; the new line did.
  let width = 160;
  let button = text_line(width, 50);
  let base = framed(&[text(width, 0..3), button.clone(), block(width, 40, WHITE)].concat());
  let head = framed(
    &[
      text(width, 0..3),
      text_line(width, 900),
      button,
      block(width, 22, WHITE),
    ]
    .concat(),
  );

  let result = diff(&base, &head);
  let shift = result.shift.as_ref().expect("a shift");
  assert_eq!(shift.segments.len(), 1, "{:?}", shift.segments);
  assert_eq!(shift.segments[0].dy(), 18);
  let left = left_over(&result).expect("a change");
  assert!(inside(left, band(0, 54, width as u32, 12)), "{left:?}");
}

fn rows(source_y: u32, y: u32, height: u32) -> AlignedRows {
  AlignedRows {
    source_y,
    y,
    height,
  }
}

#[test]
fn an_inserted_block_leaves_the_base_blank() {
  let width = 200;
  let base = text(width, 0..20);
  let mut head = base.clone();
  head.splice(90..90, block(width, 30, [200, 30, 30, 255]));

  let shift = diff(&base, &head).shift.expect("a shift");
  let alignment = shift.alignment.expect("an alignment");

  assert_eq!(alignment.height, 390);
  assert_eq!(alignment.base, [rows(0, 0, 90), rows(90, 120, 270)]);
  assert_eq!(alignment.head, [rows(0, 0, 390)]);
  // Once lined up, nothing differs: the banner faces a blank.
  assert_eq!(
    (alignment.mask.width(), alignment.mask.height()),
    (200, 390)
  );
  assert_eq!(alignment.mask.count(), 0);
}

#[test]
fn a_removed_block_leaves_the_head_blank() {
  let width = 200;
  let mut base = text(width, 0..20);
  base.splice(90..90, block(width, 30, [200, 30, 30, 255]));
  let head = text(width, 0..20);

  let shift = diff(&base, &head).shift.expect("a shift");
  let alignment = shift.alignment.expect("an alignment");

  assert_eq!(alignment.height, 390);
  assert_eq!(alignment.base, [rows(0, 0, 390)]);
  assert_eq!(alignment.head, [rows(0, 0, 90), rows(90, 120, 270)]);
  assert_eq!(alignment.mask.count(), 0);
}

#[test]
fn replaced_content_is_paired_from_the_top() {
  let width = 200;
  let mut base = text(width, 0..20);
  let mut head = base.clone();
  base.splice(90..90, block(width, 60, [200, 30, 30, 255]));
  head.splice(90..90, block(width, 100, [30, 30, 200, 255]));

  let shift = diff(&base, &head).shift.expect("a shift");
  let alignment = shift.alignment.expect("an alignment");

  // The old block faces the top of the new one, and the blank comes after.
  assert_eq!(alignment.base, [rows(0, 0, 150), rows(150, 190, 270)]);
  assert_eq!(alignment.head, [rows(0, 0, 460)]);
  // What differs is the old block against the top of the new one.
  assert_eq!(alignment.mask.bounds(), Some(band(0, 90, 200, 60)));
  assert_eq!(alignment.mask.count(), 60 * 200);
}

#[test]
fn a_page_that_comes_back_level_is_cut_twice() {
  let width = 200;
  let base = text(width, 0..20);
  let mut head = base.clone();
  // A banner after the fifth line, and the fifteenth line gone.
  head.splice(90..90, block(width, 30, [200, 30, 30, 255]));
  head.drain(282..300);

  let shift = diff(&base, &head).shift.expect("a shift");
  let alignment = shift.alignment.expect("an alignment");
  let blanks = |runs: &[AlignedRows]| runs.len() - 1;
  assert_eq!((blanks(&alignment.base), blanks(&alignment.head)), (1, 1));
  assert_eq!(alignment.height, 360 + 30);
}

#[test]
fn a_column_that_stayed_put_is_not_cut() {
  let sidebar = text(60, 100..112);
  let content = text(200, 0..12);
  let mut moved = content.clone();
  moved.splice(54..54, block(200, 24, [30, 90, 200, 255]));
  moved.truncate(content.len());

  let base = beside(&sidebar, 40, &content);
  let head = beside(&sidebar, 40, &moved);
  let shift = diff(&base, &head).shift.expect("a shift");

  // The content moved, but cutting the page across would put the sidebar
  // twenty-four rows off.
  assert!(!shift.segments.is_empty());
  assert_eq!(shift.alignment, None);

  // Beside a plain margin, the same content is cut.
  let margin = block(60, content.len(), WHITE);
  let base = beside(&margin, 40, &content);
  let head = beside(&margin, 40, &moved);
  let shift = diff(&base, &head).shift.expect("a shift");
  let alignment = shift.alignment.expect("an alignment");
  assert_eq!(alignment.base, [rows(0, 0, 54), rows(54, 78, 162)]);
  // The rows pushed off the bottom face a blank of their own.
  assert_eq!(alignment.head, [rows(0, 0, 216)]);
  assert_eq!(alignment.height, 240);
}

#[test]
fn columns_pushed_by_different_amounts_are_not_cut() {
  let (left, right) = (text(120, 0..12), text(120, 100..112));
  let pushed = |column: &[Row], by: usize| {
    let mut pushed = column.to_vec();
    pushed.splice(54..54, block(120, by, [30, 90, 200, 255]));
    pushed.truncate(column.len());
    pushed
  };

  let base = beside(&left, 40, &right);
  let head = beside(&pushed(&left, 24), 40, &pushed(&right, 48));
  let shift = diff(&base, &head).shift.expect("a shift");

  let distances: Vec<i64> = shift.segments.iter().map(ShiftSegment::dy).collect();
  assert!(
    distances.contains(&24) && distances.contains(&48),
    "{distances:?}"
  );
  assert_eq!(shift.alignment, None);
}

#[test]
fn content_that_also_slid_sideways_keeps_the_alignment() {
  // A banner pushes the page down, and a narrow block below it also slides
  // thirty columns right, as a centred element does when it widens. Lined
  // up, the block faces itself thirty columns along: movement, which the
  // aligned mask leaves out as it does content that only slid across.
  let width = 200;
  let slid = |left: usize| -> Vec<Row> {
    text(120, 30..33)
      .into_iter()
      .map(|row| [vec![WHITE; left], row, vec![WHITE; width - 120 - left]].concat())
      .collect()
  };
  let base = [text(width, 0..5), slid(10), text(width, 5..15)].concat();
  let head = [
    text(width, 0..5),
    block(width, 30, [200, 30, 30, 255]),
    slid(40),
    text(width, 5..15),
  ]
  .concat();

  let shift = diff(&base, &head).shift.expect("a shift");
  assert!(
    shift
      .segments
      .iter()
      .any(|segment| segment.dy() == 30 && segment.dx == 30),
    "{:?}",
    shift.segments
  );
  let alignment = shift.alignment.expect("an alignment");
  assert_eq!(alignment.base, [rows(0, 0, 90), rows(90, 120, 234)]);
  assert_eq!(alignment.head, [rows(0, 0, 354)]);
  assert_eq!(alignment.mask.count(), 0);
}

#[test]
fn a_card_that_grows_beside_another_is_cut_below_it() {
  // Two cards side by side over a section of text. The first gains three
  // lines under its first one, the row of cards grows by one line, and the
  // section below moves down with it. The second card stays where it was:
  // the blank cannot go where the new lines start, which would push it out
  // of line, but it can lower down, past its last line.
  let card = 120;
  let width = 2 * card + 40;
  let footer = text(width, 60..70);
  let base = [
    beside(
      &[text(card, 0..1), block(card, 36, WHITE)].concat(),
      40,
      &text(card, 20..23),
    ),
    footer.clone(),
  ]
  .concat();
  let head = [
    beside(
      &[text(card, 0..1), text(card, 900..903)].concat(),
      40,
      &[text(card, 20..23), block(card, 18, WHITE)].concat(),
    ),
    footer,
  ]
  .concat();

  let shift = diff(&base, &head).shift.expect("a shift");
  let alignment = shift.alignment.expect("an alignment");
  assert_eq!(alignment.base, [rows(0, 0, 48), rows(48, 66, 186)]);
  assert_eq!(alignment.head, [rows(0, 0, 252)]);
  // The blank faces the last new line. The two above it face the first
  // card's blank space, and are all that differs: the second card lines up
  // with itself.
  assert_eq!(alignment.mask.bounds(), Some(band(0, 18, card as u32, 30)));
}

#[test]
fn alignment_is_off_unless_asked_for() {
  let width = 200;
  let base = text(width, 0..20);
  let mut head = base.clone();
  head.splice(90..90, block(width, 30, [200, 30, 30, 255]));
  let result = compare(&page(&base), &page(&head), &Options::default()).unwrap();
  assert_eq!(result.shift.expect("a shift").alignment, None);
}

#[test]
fn a_change_under_a_shift_keeps_the_alignment() {
  let width = 200;
  let base = text(width, 0..20);
  let mut head = base.clone();
  // The twelfth line is rewritten, under a banner after the fifth.
  head.splice(198..216, text_line(width, 77));
  head.splice(90..90, block(width, 30, [200, 30, 30, 255]));

  let shift = diff(&base, &head).shift.expect("a shift");
  let alignment = shift.alignment.expect("an alignment");

  assert_eq!(alignment.base, [rows(0, 0, 90), rows(90, 120, 270)]);
  assert_eq!(alignment.head, [rows(0, 0, 390)]);
  // Lined up, the rewritten line is all that differs.
  let bounds = alignment.mask.bounds().expect("a change");
  assert!(inside(bounds, band(0, 228, 200, 12)), "{bounds:?}");
  assert!(alignment.mask.count() > 0);
}

#[test]
fn a_word_changed_under_a_shift_keeps_the_alignment() {
  let width = 200;
  let base = text(width, 0..20);
  let mut head = base.clone();
  // A word of the twelfth line is rewritten, under a banner after the fifth.
  let other = text_line(width, 77);
  for (row, other) in head[198..216].iter_mut().zip(&other) {
    row[60..90].copy_from_slice(&other[60..90]);
  }
  head.splice(90..90, block(width, 30, [200, 30, 30, 255]));

  let result = diff(&base, &head);
  let shift = result.shift.expect("a shift");
  eprintln!(
    "{:?}\n{:?}\n{:?}",
    shift.segments, shift.inserted, shift.removed
  );
  let alignment = shift.alignment.expect("an alignment");

  assert_eq!(alignment.base, [rows(0, 0, 90), rows(90, 120, 270)]);
  let bounds = alignment.mask.bounds().expect("a change");
  assert!(inside(bounds, band(60, 228, 30, 12)), "{bounds:?}");
}
