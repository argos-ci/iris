//! Which words changed, on captures of real browsers: `fixtures/words` holds
//! pages rendered by Chromium, on Linux but for `edge`, `tall-column` and
//! `paragraph-subpixel`, on macOS, which draws letters at fractions of a
//! pixel.

use std::path::{Path, PathBuf};

use iris::{compare_files, Comparison, Options, Rect, WordChange};

fn fixture(name: &str, side: &str) -> PathBuf {
  Path::new(env!("CARGO_MANIFEST_DIR"))
    .join("../../fixtures/words")
    .join(format!("{name}.{side}.png"))
}

fn run(name: &str) -> Comparison {
  let options = Options {
    alignment: true,
    words: true,
    ..Options::default()
  };
  compare_files(fixture(name, "base"), fixture(name, "head"), &options).unwrap()
}

fn words(name: &str) -> Vec<WordChange> {
  run(name).words.expect("the images differ")
}

fn rect(x: u32, y: u32, width: u32, height: u32) -> Rect {
  Rect {
    x,
    y,
    width,
    height,
  }
}

#[test]
fn finds_the_words_replaced_in_a_paragraph() {
  // "is outlined apart from what changed, and zoom…" became "is lined up
  // side by side, and zoom…": the rest only moved.
  for name in ["paragraph", "paragraph-subpixel"] {
    let changes = words(name);
    assert_eq!(changes.len(), 1, "{name}");
    assert_eq!(changes[0].removed, [rect(141, 70, 211, 14)], "{name}");
    assert_eq!(changes[0].added, [rect(141, 70, 130, 14)], "{name}");
  }
}

#[test]
fn reads_light_text_on_a_dark_background() {
  let changes = words("dark");
  assert_eq!(changes.len(), 1);
  assert_eq!(changes[0].removed, [rect(161, 90, 211, 14)]);
  assert_eq!(changes[0].added, [rect(161, 90, 130, 14)]);
}

#[test]
fn a_paragraph_that_grows_only_gains_words() {
  let result = run("grows");
  let alignment = result.shift.unwrap().alignment.unwrap();
  let changes = result.words.unwrap();
  assert_eq!(changes.len(), 1);
  assert!(changes[0].removed.is_empty());
  assert!(changes[0].cut.is_empty());
  // Over two lines, hence two areas.
  assert_eq!(changes[0].added.len(), 2);
  // What to leave out is in the mask of the alignment.
  for line in &changes[0].hidden {
    assert!(line.y + line.height <= alignment.height);
  }
}

#[test]
fn says_where_words_are_gone_from() {
  // The paragraph that grows, the other way around: "that only moved is
  // outlined | apart from what changed".
  let options = Options {
    alignment: true,
    words: true,
    ..Options::default()
  };
  let (before, after) = (fixture("grows", "head"), fixture("grows", "base"));
  let changes = compare_files(before, after, &options).unwrap().words;
  let changes = changes.unwrap();
  assert_eq!(changes.len(), 1);
  assert!(changes[0].added.is_empty());
  assert_eq!(changes[0].removed.len(), 2);
  let cut = &changes[0].cut;
  assert_eq!(cut.len(), 1);
  assert_eq!((cut[0].y, cut[0].height), (70, 14));
  assert_eq!(cut[0].x + cut[0].width, 194);
}

#[test]
fn columns_side_by_side_are_texts_of_their_own() {
  let changes = words("columns");
  assert_eq!(changes.len(), 2);
  for change in &changes {
    let left = change.hidden.iter().all(|line| line.x + line.width < 300);
    let right = change.hidden.iter().all(|line| line.x > 300);
    assert!(left || right, "{change:?}");
  }
}

#[test]
fn the_border_of_a_button_is_not_its_label() {
  let result = run("button");
  let mask = result.mask.unwrap();
  let changes = result.words.unwrap();
  assert_eq!(changes.len(), 1);
  assert_eq!(changes[0].removed, [rect(42, 36, 71, 10)]);
  assert_eq!(changes[0].added, [rect(42, 35, 90, 11)]);
  // It moved as well, and the mask still says so.
  let hidden = |x: u32, y: u32| {
    changes[0].hidden.iter().any(|line| {
      (line.x..line.x + line.width).contains(&x) && (line.y..line.y + line.height).contains(&y)
    })
  };
  let left = (0..mask.height())
    .flat_map(|y| (0..mask.width()).map(move |x| (x, y)))
    .filter(|&(x, y)| mask.is_set(x, y) && !hidden(x, y))
    .count();
  assert!(left > 0);
}

#[test]
fn a_word_of_another_colour_changed() {
  let changes = words("recolor");
  assert_eq!(changes.len(), 1);
  // "flashes the", now a link, in place.
  let link = rect(223, 52, 73, 14);
  assert!(changes[0].removed.contains(&link));
  assert!(changes[0].added.contains(&link));
}

#[test]
fn tells_small_letters_apart() {
  // Next to a day that changed: "Bili" became "Bill", at 12px, and
  // "$1,268.00" became "$1,288.00", at 11px.
  let changes = words("small-letters");
  assert_eq!(changes.len(), 2);
  assert_eq!(changes[0].removed[1], rect(289, 27, 16, 12));
  assert_eq!(changes[0].added[1], rect(296, 27, 16, 12));
  assert_eq!(changes[1].removed[1], rect(221, 105, 50, 10));
  assert_eq!(changes[1].added[1], rect(228, 105, 49, 10));
}

#[test]
fn an_underline_is_part_of_its_words() {
  // "docs" became "guide", and the link after it lost its underline.
  let changes = words("underline-removed");
  assert_eq!(changes.len(), 1);
  assert_eq!(changes[0].removed[1], rect(135, 28, 190, 11));
  assert_eq!(changes[0].added[1], rect(140, 28, 190, 14));
  // The same change next to a link that kept it.
  let changes = words("underline-kept");
  assert_eq!(changes.len(), 1);
  assert_eq!(changes[0].removed, [rect(85, 28, 29, 11)]);
  assert_eq!(changes[0].added, [rect(85, 28, 34, 14)]);
}

#[test]
fn an_underline_changes_under_words_that_stayed() {
  // "docs" lost its underline where it was, and "10" became "12".
  let changes = words("underline-in-place");
  assert_eq!(changes.len(), 1);
  let marks = [rect(53, 20, 30, 14), rect(184, 20, 15, 14)];
  assert_eq!(changes[0].removed, marks);
  assert_eq!(changes[0].added, marks);
}

#[test]
fn each_link_of_a_line_has_its_own_underline() {
  // "Open" became "Reopen", and the red link after the blue one lost its
  // underline: "contact us now", all of it.
  let changes = words("underline-two-colors");
  assert_eq!(changes.len(), 1);
  assert_eq!(changes[0].removed[1..], [rect(113, 20, 94, 14)]);
  assert_eq!(changes[0].added[1..], [rect(128, 20, 94, 14)]);
}

#[test]
fn a_pale_underline_counts() {
  // "docs" became "guide", and "contact us" lost its light grey underline.
  let changes = words("underline-pale");
  assert_eq!(changes.len(), 1);
  assert_eq!(changes[0].removed[1..], [rect(127, 20, 64, 14)]);
  assert_eq!(changes[0].added[1..], [rect(132, 20, 64, 14)]);
}

#[test]
fn a_slight_change_of_colour_counts() {
  // The link went from #2563eb to #1d4ed8 where it was.
  let changes = words("recolor-slight");
  let link = rect(39, 6, 115, 11);
  assert_eq!(changes[0].removed, [link]);
  assert_eq!(changes[0].added, [link]);
}

#[test]
fn leaves_what_is_no_word_between_two_to_the_mask() {
  // A progress bar, and text too light to be told from a border.
  for (name, columns) in [("bar", 55..205), ("faint", 71..148)] {
    let result = run(name);
    let changes = result.words.unwrap();
    assert!(!changes.is_empty(), "{name}");
    let mask = result.mask.unwrap();
    let differs = |x: u32| (0..mask.height()).any(|y| mask.is_set(x, y));
    assert!(columns.clone().any(differs), "{name}");
    let mut hidden = changes.iter().flat_map(|change| &change.hidden);
    let clear = hidden.all(|line| line.x + line.width <= columns.start || line.x >= columns.end);
    assert!(clear, "{name}");
  }
}

#[test]
fn reads_large_text_as_one() {
  // On a phone, at three pixels for one, lines are far apart: "or" became
  // "instead of the", and fourteen lines moved.
  let changes = words("tall-text");
  assert_eq!(changes.len(), 1);
  assert_eq!(changes[0].hidden.len(), 14);
  assert_eq!(changes[0].removed, [rect(475, 68, 43, 48)]);
  assert_eq!(changes[0].added, [rect(477, 68, 301, 48)]);
}

#[test]
fn words_out_of_line_changed() {
  // "$49 per seat" is two pixels lower than the text around it.
  let changes = words("out-of-line");
  assert_eq!(changes.len(), 1);
  assert_eq!(changes[0].removed[1], rect(232, 28, 81, 14));
  assert_eq!(changes[0].added[1], rect(254, 28, 82, 16));
}

#[test]
fn columns_with_level_changes_are_texts_of_their_own() {
  let changes = words("columns-level");
  assert_eq!(changes.len(), 2);
  for change in &changes {
    assert_eq!((change.removed.len(), change.added.len()), (1, 1));
  }
}

#[test]
fn cards_side_by_side_are_texts_of_their_own() {
  // One came first and pushed each of the others to the next place, too close
  // for a gutter between the two columns.
  let changes = words("cards");
  assert_eq!(changes.len(), 2);
  for (change, x) in changes.iter().zip([33, 285]) {
    // A title, three lines and a day, in each of two cards.
    assert_eq!((change.removed.len(), change.added.len()), (10, 10));
    let marks = change.removed.iter().chain(&change.added);
    for mark in marks {
      assert!(mark.x + 1 >= x && mark.x + mark.width < x + 210, "{mark:?}");
    }
    assert_eq!(change.cut, []);
  }
}

#[test]
fn a_column_of_numbers_is_not_a_rule() {
  // 40 numbers changed. A few are told as moved: another row had them.
  let changes = words("tall-column");
  let count = |side: fn(&WordChange) -> usize| changes.iter().map(side).sum::<usize>();
  assert!(count(|change| change.removed.len()) >= 38);
  assert!(count(|change| change.added.len()) >= 38);
}

#[test]
fn a_cut_stays_within_the_image() {
  // The last word of a line that ends where the image does.
  let changes = words("edge");
  assert_eq!(changes.len(), 1);
  assert_eq!(changes[0].cut, [rect(299, 4, 1, 11)]);
}

#[test]
fn leaves_what_is_no_change_of_words_to_the_mask() {
  for name in ["background", "border", "photo"] {
    let result = run(name);
    assert!(result.mask.is_some(), "{name}");
    assert_eq!(result.words, Some(vec![]), "{name}");
  }
}

#[test]
fn says_nothing_unless_asked() {
  let (base, head) = (fixture("paragraph", "base"), fixture("paragraph", "head"));
  let with = run("paragraph");
  let without = compare_files(&base, &head, &Options::default()).unwrap();
  assert_eq!(without.words, None);
  // And asking changes nothing else.
  assert_eq!(
    (without.score, &without.mask, &without.fingerprint),
    (with.score, &with.mask, &with.fingerprint)
  );
  let options = Options {
    words: true,
    ..Options::default()
  };
  assert_eq!(compare_files(&base, &base, &options).unwrap().words, None);
}
