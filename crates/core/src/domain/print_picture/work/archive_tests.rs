//! What [`PictureWork`] asks an archive for and gives it.

use super::tests::*;
use super::*;
use crate::domain::print_picture::{Covered, PixelSize, portrait_image};
use crate::sources::klipper::BedPoint;

const BED: Bed = Bed { min: BedPoint { x: -20.0, y: -20.0 }, max: BedPoint { x: 60.0, y: 60.0 } };

fn facts() -> Event {
    Event::Facts("a".into())
}

/// Prepares the file and draws it.
fn drawn(text: &str) -> Host {
    let mut host = Host::with_archive(&[("a", text)]);
    host.prepare("a");
    host.run();
    host
}

/// All of the height, and this width around the middle.
fn middle_of(wide: &PictureImage, width: u32) -> PictureImage {
    assert!(wide.width > 2 * wide.height, "it should fill a wide tile");
    let side = (wide.width - width) / 2;
    let columns = (side * 4) as usize..((side + width) * 4) as usize;
    let rows = wide.pixels.chunks_exact((wide.width * 4) as usize);
    PictureImage { width, height: wide.height, pixels: rows.flat_map(|row| row[columns.clone()].to_vec()).collect() }
}

fn image(host: &Host) -> &PictureImage {
    &host.picture.as_ref().expect("a picture").image
}

#[test]
fn a_drawing_is_kept_once_its_picture_is_shown() {
    let mut host = Host::with_archive(&[("a", &tower_without_outline(10))]);
    host.prepare("a");
    assert_eq!(
        host.run(),
        [facts(), Event::Recall(Recalled::Nothing), Event::Load(0), Event::Load(0), show("a"), Event::Keep(true)]
    );
    assert_eq!(host.run(), []);
}

#[test]
fn after_a_restart_the_same_picture_comes_without_reading() {
    let mut host = drawn(&tower_with_colour_change());
    let before = image(&host).clone();
    host = host.restarted();
    host.prepare("a");
    assert_eq!(host.run(), [facts(), Event::Recall(Recalled::Drawing), show("a")]);
    assert_eq!(*image(&host), before);
}

#[test]
fn a_kept_drawing_takes_other_spools_and_another_bed() {
    let text = tower_with_colour_change();
    let wanted = PictureOrder { bed: Some(BED), ..coloured(Some("a"), &[YELLOW]) };
    let mut fresh = Host::with(&[("a", &text)]);
    fresh.work.order(Some(wanted.clone()));
    fresh.run();

    let mut host = drawn(&text).restarted();
    host.work.order(Some(wanted));
    assert_eq!(host.run(), [facts(), Event::Recall(Recalled::Drawing), show("a")]);
    assert_eq!(image(&host), image(&fresh));
}

#[test]
fn a_finished_print_is_shown_from_the_archive() {
    let mut host = drawn(&tower(10)).restarted();
    host.work.moment(ended(PrintState::Complete, "a"));
    assert_eq!(host.run(), [facts(), Event::Recall(Recalled::Drawing), show("a")]);
}

#[test]
fn the_portrait_has_the_colours_of_the_file_and_the_bed() {
    let text = tower(10);
    let mut host = Host::with_archive(&[("a", &text)]);
    host.work.order(Some(PictureOrder { bed: Some(BED), ..coloured(Some("a"), &[RED]) }));
    host.run();
    let portrait = host.archive["a"].portrait.clone().unwrap();

    let mut sliced = Host::with(&[("a", &text)]);
    sliced.work.order(Some(PictureOrder { bed: Some(BED), ..coloured(Some("a"), &[BLUE]) }));
    sliced.run();

    assert_eq!(middle_of(&portrait.image, image(&sliced).width), *image(&sliced));
    let facts = facts_of("a", &text, 1.0);
    assert_eq!(portrait_image(&portrait.bytes, &facts), Some(portrait.image));
    assert_eq!(portrait_image(&portrait.bytes, &FileFacts { modified: 2.0, ..facts }), None);
}

#[test]
fn another_size_is_drawn_again_without_measuring() {
    let mut host = drawn(&tower_without_outline(10)).restarted();
    let size = PixelSize { width: 217, height: 217 };
    host.work.order(Some(PictureOrder { place: size.into(), ..order(Some("a")) }));
    assert_eq!(host.run(), [facts(), Event::Recall(Recalled::Extent), Event::Load(0), show("a"), Event::Keep(true)]);
}

#[test]
fn a_page_that_covers_more_gets_a_drawing_of_its_own() {
    let mut host = drawn(&tower_without_outline(10)).restarted();
    let place = PicturePlace { size: SIZE, covered: Covered { top: 0, right: 20 } };
    host.work.order(Some(PictureOrder { place, ..order(Some("a")) }));
    assert_eq!(host.run(), [facts(), Event::Recall(Recalled::Extent), Event::Load(0), show("a"), Event::Keep(true)]);
}

/// First and last column and row with something of the part.
fn bounds(image: &PictureImage) -> [[usize; 2]; 2] {
    let width = image.width as usize;
    let filled = |index: &usize| image.pixels[index * 4 + 3] > 0;
    let places: Vec<usize> = (0..image.pixels.len() / 4).filter(filled).collect();
    [|place: usize, width: usize| place % width, |place, width| place / width].map(|side| {
        let sides = || places.iter().map(|place| side(*place, width));
        [sides().min().expect("a part"), sides().max().expect("a part")]
    })
}

#[test]
fn the_part_keeps_clear_of_the_covered_strips_and_is_in_the_middle_of_the_portrait() {
    let mut host = Host::with_archive(&[("a", &tower(10))]);
    let place = PicturePlace { size: PixelSize { width: 240, height: 140 }, covered: Covered { top: 14, right: 64 } };
    host.work.order(Some(PictureOrder { place, ..order(Some("a")) }));
    host.run();

    let [columns, rows] = bounds(image(&host));
    assert!(columns[1] < 240 - 64, "{columns:?}");
    assert!(rows[0] >= 14, "{rows:?}");

    let portrait = host.archive["a"].portrait.clone().unwrap().image;
    // A list shows a square out of its middle.
    assert!(portrait.height >= 240 - 64);
    for (side, [first, last]) in [portrait.width, portrait.height].into_iter().zip(bounds(&portrait)) {
        let off_centre = (first + last) as f32 / 2.0 - side as f32 / 2.0;
        assert!(off_centre.abs() <= 3.0, "{first} to {last} of {side}");
    }
}

#[test]
fn a_print_starts_with_the_kept_extent() {
    let text = tower_without_outline(10);
    let mut host = drawn(&text).restarted();
    host.work.moment(printing("a", &text, 4, 1));
    assert_eq!(host.run(), [facts(), Event::Recall(Recalled::Drawing), Event::Load(0), show("a")]);
}

#[test]
fn a_print_read_to_its_end_keeps_the_extent() {
    let text = tower_without_outline(10);
    let mut host = Host::with_archive(&[("a", &text)]);
    host.work.moment(printing("a", &text, 9, 3));
    let events = host.run();
    assert_eq!(events.iter().filter(|event| **event == Event::Keep(false)).count(), 1, "{events:?}");

    host = host.restarted();
    host.prepare("a");
    assert_eq!(host.run(), [facts(), Event::Recall(Recalled::Extent), Event::Load(0), show("a"), Event::Keep(true)]);
}

#[test]
fn a_print_without_one_of_its_objects_is_not_kept_as_the_whole_part() {
    let text = two_towers(10);
    let mut host = Host::with_archive(&[("a", &text)]);
    host.work.moment(excluding(printing("a", &text, 4, 1), &["B"]));
    host.run();
    host.work.moment(ended(PrintState::Complete, "a"));
    let events = host.run();
    assert!(events.contains(&show("a")));
    assert!(!events.contains(&Event::Keep(true)), "{events:?}");
}

#[test]
fn a_kept_whole_part_does_not_stand_for_a_print_without_one_of_its_objects() {
    let text = two_towers(10);
    let mut host = drawn(&text).restarted();
    host.work.moment(excluding(printing("a", &text, 4, 1), &["B"]));
    host.run();
    host.work.moment(ended(PrintState::Complete, "a"));
    host.run();
    assert!(host.whole_ink([15.0, 0.0], 2.0).is_some());
    assert!(host.whole_ink([55.0, 0.0], 2.0).is_none_or(|ink| ink.layer < 10));
}

#[test]
fn another_filament_during_the_print_is_not_kept() {
    let text = tower(10);
    let mut host = Host::with_archive(&[("a", &text)]);
    host.work.moment(printing("a", &text, 4, 1));
    host.run();
    host.work.order(Some(coloured(None, &[YELLOW])));
    host.run();
    host.work.moment(ended(PrintState::Complete, "a"));
    assert!(!host.run().contains(&Event::Keep(true)));
}

#[test]
fn damaged_bytes_are_no_drawing_and_no_fault() {
    let text = tower(3);
    let host = drawn(&text);
    let kept = host.archive["a"].drawing.clone();
    let facts = facts_of("a", &text, 1.0);
    let is_usable = |bytes: &[u8]| kept::unpacked(bytes, &facts, SIZE.into()).is_some();
    assert!(is_usable(&kept));
    for cut in [0, 1, 40, kept.len() / 2, kept.len() - 20] {
        assert!(!is_usable(&kept[..cut]), "cut at {cut}");
    }
    for at in (0..kept.len()).step_by(97) {
        let mut damaged = kept.clone();
        damaged[at] ^= 0x55;
        // Whatever it comes to: no panic, also not when it is shown.
        if let Some(mut whole) = kept::unpacked(&damaged, &facts, SIZE.into()).and_then(|kept| kept.whole) {
            whole.picture();
        }
    }

    let mut host = host.restarted();
    host.archive.get_mut("a").unwrap().drawing.truncate(100);
    host.prepare("a");
    assert_eq!(
        host.run(),
        [Event::Facts("a".into()), Event::Recall(Recalled::Damaged), Event::Load(0), show("a"), Event::Keep(true)]
    );
}

#[test]
fn a_changed_file_is_not_taken_for_the_kept_one() {
    let mut host = drawn(&tower(10));
    host.add("a", &tower(12), 2.0);
    host = host.restarted();
    host.prepare("a");
    let events = host.run();
    assert_eq!(events[1], Event::Recall(Recalled::Damaged), "the archive would not even have it");
    assert!(events.contains(&Event::Load(0)));
}

/// Nothing prepared, and the lists want pictures of these files.
fn wanted_by_the_lists(files: &[(&str, f64)]) -> PictureOrder {
    let ahead = files.iter().map(|&(name, modified)| AheadFile { filename: name.into(), modified }).collect();
    PictureOrder { bed: Some(BED), ahead, ..order(None) }
}

/// The files in the order they were read or taken from the archive.
fn handled(events: &[Event]) -> Vec<&str> {
    events.iter().filter_map(|event| if let Event::Facts(name) = event { Some(name.as_str()) } else { None }).collect()
}

#[test]
fn pictures_for_the_lists_are_drawn_one_after_the_other_and_not_shown() {
    let mut host = Host::with_archive(&[("a", &tower(10)), ("b", &tower(10))]);
    host.work.order(Some(wanted_by_the_lists(&[("b", 1.0), ("a", 1.0)])));
    let events = host.run();
    assert_eq!(handled(&events), ["b", "a"]);
    assert_eq!(events.iter().filter(|event| **event == Event::Keep(true)).count(), 2, "{events:?}");
    assert!(!events.iter().any(|event| matches!(event, Event::Show(_) | Event::ShowNone)), "{events:?}");
    assert_eq!(host.run(), []);

    let mut host = host.restarted();
    host.work.order(Some(wanted_by_the_lists(&[("b", 1.0), ("a", 1.0)])));
    assert!(!host.run().iter().any(|event| matches!(event, Event::Load(_) | Event::Keep(_))));
}

#[test]
fn a_picture_drawn_for_the_lists_is_the_one_drawn_for_the_page() {
    let text = tower_with_colour_change();
    let mut ahead = Host::with_archive(&[("a", &text)]);
    ahead.work.order(Some(wanted_by_the_lists(&[("a", 1.0)])));
    ahead.run();
    let mut prepared = Host::with_archive(&[("a", &text)]);
    prepared.work.order(Some(PictureOrder { bed: Some(BED), ..order(Some("a")) }));
    prepared.run();
    assert_eq!(ahead.archive["a"].portrait, prepared.archive["a"].portrait);
}

#[test]
fn a_file_of_the_lists_that_cannot_be_drawn_does_not_hold_up_the_others() {
    let mut host = Host::with_archive(&[("empty", "G28\n"), ("b", &tower(10))]);
    host.work.order(Some(wanted_by_the_lists(&[("missing", 1.0), ("empty", 1.0), ("b", 1.0)])));
    assert_eq!(handled(&host.run()), ["missing", "empty", "b"]);
    assert_eq!(host.archive.keys().collect::<Vec<_>>(), ["b"]);
    assert_eq!(host.run(), []);
}

#[test]
fn a_prepared_file_and_a_print_go_before_the_lists() {
    let text = tower(10);
    let ahead = wanted_by_the_lists(&[("b", 1.0)]);
    let mut host = Host::with_archive(&[("a", &text), ("b", &text)]);
    host.work.order(Some(PictureOrder { prepared: Some("a".into()), ..ahead.clone() }));
    assert_eq!(handled(&host.run()), ["a"]);

    host.work.moment(printing("a", &text, 4, 1));
    host.work.order(Some(ahead));
    assert!(!host.run().contains(&Event::Facts("b".into())));

    host.work.moment(ended(PrintState::Standby, ""));
    let events = host.run();
    assert!(events.contains(&Event::ShowNone) && events.contains(&Event::Facts("b".into())), "{events:?}");
}

#[test]
fn a_file_prepared_while_it_is_drawn_for_the_lists_goes_on() {
    let mut host = Host::with_archive(&[("a", &tower(10))]);
    host.work.order(Some(wanted_by_the_lists(&[("a", 1.0)])));
    while host.step().is_some_and(|event| !matches!(event, Some(Event::Load(_)))) {}
    host.work.order(Some(PictureOrder { prepared: Some("a".into()), ..wanted_by_the_lists(&[("a", 1.0)]) }));
    let events = host.run();
    assert!(!events.iter().any(|event| matches!(event, Event::Facts(_) | Event::Load(0))), "{events:?}");
    assert!(events.contains(&show("a")));
}

#[test]
fn drawing_for_the_lists_rests_while_they_are_out_of_sight_and_goes_on_where_it_was() {
    let mut host = Host::with_archive(&[("a", &tower(10))]);
    let in_sight = wanted_by_the_lists(&[("a", 1.0)]);
    let out_of_sight = PictureOrder { is_ahead_resting: true, ..in_sight.clone() };
    host.work.order(Some(out_of_sight.clone()));
    assert_eq!(host.run(), []);

    host.work.order(Some(in_sight.clone()));
    while host.step().is_some_and(|event| !matches!(event, Some(Event::Load(_)))) {}
    host.work.order(Some(out_of_sight));
    assert_eq!(host.run(), []);

    host.work.order(Some(in_sight));
    assert_eq!(host.run(), [Event::Keep(true)]);
}

#[test]
fn a_file_that_changes_is_drawn_again_for_the_lists_once_all_know_the_change() {
    let mut host = Host::with_archive(&[("a", &tower(10))]);
    host.work.order(Some(wanted_by_the_lists(&[("a", 1.0)])));
    host.run();

    let text = tower(12);
    host.add("a", &text, 2.0);
    host.work.order(Some(wanted_by_the_lists(&[("a", 2.0)])));
    let events = host.run();
    assert!(events.contains(&Event::Keep(true)), "{events:?}");
    assert_eq!(host.archive["a"].facts.modified, 2.0);

    host.work.order(Some(wanted_by_the_lists(&[("a", 3.0)])));
    assert!(!host.run().contains(&Event::Keep(true)));
    host.add("a", &text, 3.0);
    host.work.facts("a", Some(facts_of("a", &text, 3.0)));
    assert!(host.run().contains(&Event::Keep(true)));
}
