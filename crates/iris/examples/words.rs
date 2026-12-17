//! Which words of each diff changed.
//!
//!   cargo run --release -p iris --example words -- DIR
//!
//! `DIR` holds pairs named `NAME.base.png` and `NAME.head.png`. Prints one
//! line of JSON per pair: what the comparison takes without the words and
//! with them, in milliseconds, and the texts found.
use std::path::Path;
use std::time::Instant;

use iris::{compare, Image, Options, Rect};

fn main() {
  let directory = std::env::args().nth(1).expect("a directory of pairs");
  let directory = Path::new(&directory);
  let mut names: Vec<String> = std::fs::read_dir(directory)
    .unwrap()
    .filter_map(|entry| {
      let name = entry.unwrap().file_name().into_string().unwrap();
      name.strip_suffix(".base.png").map(str::to_owned)
    })
    .collect();
  names.sort();

  for name in names {
    let open = |side: &str| Image::open(directory.join(format!("{name}.{side}.png"))).unwrap();
    let (base, head) = (open("base"), open("head"));
    let run = |words: bool| {
      let options = Options {
        alignment: true,
        words,
        ..Options::default()
      };
      let start = Instant::now();
      let result = compare(&base, &head, &options).unwrap();
      (start.elapsed().as_secs_f64() * 1e3, result)
    };
    let (without, _) = run(false);
    let (with, result) = run(true);
    let list = |rects: &[Rect]| {
      let rects: Vec<String> = rects
        .iter()
        .map(|rect| format!("[{},{},{},{}]", rect.x, rect.y, rect.width, rect.height))
        .collect();
      format!("[{}]", rects.join(","))
    };
    let words: Vec<String> = result
      .words
      .iter()
      .flatten()
      .map(|change| {
        format!(
          r#"{{"hidden":{},"removed":{},"added":{},"cut":{}}}"#,
          list(&change.hidden),
          list(&change.removed),
          list(&change.added),
          list(&change.cut)
        )
      })
      .collect();
    println!(
      r#"{{"name":"{name}","without":{without:.2},"with":{with:.2},"words":[{}]}}"#,
      words.join(",")
    );
  }
}
