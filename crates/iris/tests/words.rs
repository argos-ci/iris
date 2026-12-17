//! Which words changed, on captures of real browsers: `fixtures/words` holds
//! pages rendered by Chromium, on Linux but for `paragraph-subpixel`, on
//! macOS, which draws letters at fractions of a pixel.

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
