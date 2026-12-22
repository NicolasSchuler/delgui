//! Presses, types, drops and closes at random, and checks after every step what
//! must hold in any window.
//!
//! The suite makes a few short runs with fixed seeds. For a longer hunt set
//! `DELGUI_RANDOM_SEEDS=1..40` and `DELGUI_RANDOM_STEPS=500`, and run this one
//! test with `cargo test`, because nextest stops a test after 30 seconds. A
//! failure names its seed and the steps that led to it. Rendering runs on its
//! own thread, so a seed repeats the input and not every timing.

use egui::Modifiers;
use egui_kittest::kittest::{NodeT as _, Queryable as _};

use super::window::{Window, drop_at, file, keystroke, open_sized, plain};
use super::*;
use crate::desktop::answers;

pub(super) struct Random(u64);

impl Random {
    pub(super) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub(super) fn below(&mut self, end: usize) -> usize {
        (self.next() % end as u64) as usize
    }

    pub(super) fn one_of<T: Copy>(&mut self, choices: &[T]) -> T {
        choices[self.below(choices.len())]
    }
}

const TEXTS: [&str; 9] = [
    "one\ntwo\nthree\nfour\nfive\nsix\n", "one\ntwo, theirs\nthree\nfour\nfive\nsix, theirs\n",
    "", "\n", "no newline at the end", "one\r\ntwo\r\n", "ä€😀 wide\n\ttab\n\u{202e}bidi\n",
    // What makes a line hard to draw, in two versions and too long for one half of a diff.
    concat!(
        "\u{5E9}\u{5B8}\u{5DC}\u{5D5}\u{5DD} (\u{5B8}) 1\u{fe0f}\u{20e3} 👩\u{200d}💻 \u{e17}\u{e33} \u{631}\u{64e}\u{628} \u{662}\u{660}, ",
        "all of it in a single line that has to be broken somewhere, 中文 included\n",
    ),
    concat!(
        "\u{5E9}\u{5B7}\u{5DC}\u{5D5}\u{5DD} (\u{5B7}) 2\u{fe0f}\u{20e3} 👨\u{200d}💻 \u{e17}\u{e32} \u{631}\u{628} \u{662}\u{661}, ",
        "all of it in a single line that has to be broken somewhere, 日本 included\n",
    ),
];

/// The seeds and the number of steps to run with.
pub(super) fn runs() -> (Range<u64>, usize) {
    let read = |name: &str| std::env::var(name).ok();
    let steps = read("DELGUI_RANDOM_STEPS").map_or(80, |steps| steps.parse().expect("a number of steps"));
    let seeds = read("DELGUI_RANDOM_SEEDS").map_or(1..4, |seeds| {
        let (first, last) = seeds.split_once("..").expect("seeds as FIRST..LAST");
        first.parse().unwrap()..last.parse().unwrap()
    });
    (seeds, steps)
}

#[test]
fn random_use_never_breaks_the_window() {
    let (seeds, steps) = runs();
    for seed in seeds {
        use_at_random(seed, steps);
    }
}

fn use_at_random(seed: u64, steps: usize) {
    answers::clear();
    let mut random = Random::new(seed);
    let dir = tempfile::tempdir().unwrap();
    let texts: Vec<PathBuf> = TEXTS.iter().enumerate()
        .map(|(n, text)| file(dir.path(), &format!("text{n}.txt"), text)).collect();
    let binary = dir.path().join("binary.bin");
    std::fs::write(&binary, [0, 159, 146, 150, 0, 1]).unwrap();
    let merged = file(dir.path(), "merged.txt", "<<<<<<< ours\nx\n=======\ny\n>>>>>>> theirs\n");
    let pick = |random: &mut Random| texts[random.below(texts.len())].clone();
    let launch = match random.below(5) {
        0 => Launch::default(),
        1 => Launch { files: random.one_of(&[&texts[..2], &texts[7..]]).to_vec(), ..Launch::default() },
        2 => Launch { files: vec![texts[0].clone(), texts[1].clone()], combine: true, ..Launch::default() },
        3 => Launch { files: (0..3).map(|_| pick(&mut random)).collect(), ..Launch::default() },
        _ => Launch {
            files: vec![texts[0].clone(), texts[1].clone(), texts[5].clone()],
            mergetool: Some(MergeTool { merged, resolved: Arc::default() }),
            ..Launch::default()
        },
    };
    let size = random.one_of(&[Vec2::new(1240.0, 860.0), Vec2::new(720.0, 480.0)]);
    let mut window = open_sized(size, plain(), launch);
    answers::copy("from the clipboard\n");
    let mut log = Vec::new();
    for step in 0..steps {
        // Every other file dialog is answered, the rest are cancelled.
        if step % 2 == 0 {
            answers::next_path(dir.path().join(random.one_of(&["text0.txt", "saved.txt", "missing/folder.txt"])));
        }
        log.push(match random.below(20) {
            0..=10 => press_any_control(&mut window, &mut random),
            11 | 12 => {
                let typed = random.one_of(&["x", "\n", "two", "-- ", "😀", "\u{5B8}", "❤\u{fe0f}"]);
                window.event(egui::Event::Text(typed.into()));
                format!("type {typed:?}")
            }
            13..=15 => {
                let bindings = keys::bindings();
                let binding = &bindings[random.below(bindings.len())];
                let (modifiers, key) = binding.chord();
                keystroke(modifiers, key).into_iter().for_each(|event| window.event(event));
                format!("shortcut: {}", binding.describe)
            }
            16 => {
                let key = random.one_of(&[
                    Key::Escape, Key::Tab, Key::Enter, Key::Space, Key::ArrowDown, Key::ArrowRight,
                    Key::Backspace, Key::PageDown, Key::End,
                ]);
                window.key_press(key);
                format!("key {key:?}")
            }
            17 => {
                let at = egui::pos2(random.below(size.x as usize) as f32, random.below(size.y as usize) as f32);
                let files: Vec<PathBuf> = (0..=random.below(3))
                    .map(|_| if random.below(6) == 0 { binary.clone() } else { pick(&mut random) })
                    .collect();
                // Not every desktop says where files are dropped.
                let at = (random.below(3) > 0).then_some(at);
                drop_at(&mut window, at, &files);
                format!("drop {} files at {at:?}", files.len())
            }
            18 => {
                std::fs::write(pick(&mut random), random.one_of(&TEXTS)).unwrap();
                "rewrite a file".into()
            }
            _ => {
                window.input_mut().viewports.get_mut(&egui::ViewportId::ROOT).unwrap()
                    .events.push(egui::ViewportEvent::Close);
                "ask to close".into()
            }
        });
        let frames = 1 + random.below(4);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for _ in 0..frames {
                window.step();
                std::thread::sleep(Duration::from_millis(random.next() % 8));
            }
            check(window.state());
        }));
        if let Err(panic) = outcome {
            let said = panic.downcast_ref::<String>().map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied()).unwrap_or("a panic without a message");
            panic!("seed {seed}, step {step}: {said}\n  {}", log[log.len().saturating_sub(14)..].join("\n  "));
        }
    }
}

pub(super) fn press_any_control(window: &mut Window, random: &mut Random) -> String {
    use egui::accesskit::Role;
    let controls: Vec<(String, egui::Pos2)> = window.get_all_by(|_| true).filter_map(|node| {
        let control = node.accesskit_node();
        let pressable = matches!(
            control.role(),
            Role::Button | Role::CheckBox | Role::RadioButton | Role::Tab | Role::MenuItem | Role::ComboBox
                | Role::TextInput | Role::MultilineTextInput | Role::Slider | Role::SpinButton | Role::Link
        ) && !control.is_disabled();
        let bounds = control.bounding_box().filter(|bounds| pressable && bounds.area() > 0.0)?;
        let middle = egui::pos2(bounds.x0.midpoint(bounds.x1) as f32, bounds.y0.midpoint(bounds.y1) as f32);
        Some((format!("{:?} {}", control.role(), control.label().unwrap_or_default()), middle))
    }).collect();
    if controls.is_empty() {
        return "nothing to press".into();
    }
    let (name, pos) = controls[random.below(controls.len())].clone();
    window.event(egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        window.event(egui::Event::PointerButton {
            pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::default(),
        });
    }
    format!("press {name:?}")
}

fn check(app: &App) {
    assert!((2..=MAX_PANELS).contains(&app.panels.len()), "{} panels", app.panels.len());
    let (reference, shown) = (app.reference, app.shown);
    assert!(reference < app.panels.len() && shown < app.panels.len() && reference != shown, "{reference} against {shown}");
    assert!(app.panels.iter().filter(|panel| panel.result).count() <= 1, "two results");
    if app.is_fresh() && app.reports_no_differences() && app.effective_options().ignore.describe().is_none() {
        assert_eq!(app.panels[reference].text, app.panels[shown].text, "called identical");
    }
}
