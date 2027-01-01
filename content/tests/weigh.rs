use std::path::Path;

use content::{Drawn, Picture, Quality, load, weigh};
use image::{Rgba, RgbaImage};

/// A figure of 24×24 points with something around it that cannot be seen.
fn drawn(name: &str, is_icon: bool, map: Option<&str>) -> Drawn {
    let image = RgbaImage::from_fn(192, 192, |x, y| match x.abs_diff(96).max(y.abs_diff(96)) {
        ..80 => Rgba([(x * 3) as u8, (y * 5) as u8, (x * y / 9) as u8, 255]),
        _ => Rgba([0; 4]),
    });
    Drawn {
        picture: Picture {
            name: name.to_owned(),
            density: 8,
            image,
        },
        is_icon,
        map: map.map(str::to_owned),
    }
}

/// Whoever asks what it weighs gets the pages that the players get.
#[test]
fn with_nothing_drawn_it_is_what_the_game_loads() {
    let data = Path::new("../data");
    let (bundle, alone) = weigh(data, &[]).unwrap();
    assert!(bundle == load(data).unwrap());
    assert!(alone.keys().eq(bundle.sprites.keys()));
    assert!(alone.values().all(|alone| alone.bytes > 0));
    // It has its page to itself, so there is nothing to divide.
    let rug = &bundle.pages[usize::from(bundle.sprites["rug"].page)];
    assert_eq!(alone["rug"].quality, Quality::Good);
    assert_eq!(
        alone["rug"].bytes,
        rug.strips.iter().map(Vec::len).sum::<usize>()
    );
}

/// Their names are not those of anything that will ever be drawn: the pictures of `art/` come into
/// the game one day.
#[test]
fn a_drawn_picture_goes_to_the_page_that_it_will_be_on() {
    let data = Path::new("../data");
    let before = load(data).unwrap();
    let (bundle, alone) = weigh(
        data,
        &[
            drawn("probe_figure", false, None),
            drawn("probe_icon", true, None),
            drawn("probe_book", false, Some("attic")),
            // The game knows better than the folder where it belongs.
            drawn("hedgehog", true, None),
        ],
    )
    .unwrap();
    assert_eq!(bundle.sprites.len(), before.sprites.len() + 3);
    for (name, map, quality) in [
        ("probe_figure", None, Quality::Exact),
        ("probe_icon", None, Quality::Fine),
        ("probe_book", Some("attic"), Quality::Exact),
        ("hedgehog", Some("town"), Quality::Exact),
    ] {
        let sprite = bundle.sprites[name];
        let page = &bundle.pages[usize::from(sprite.page)];
        assert_eq!(page.map.as_deref(), map, "{name}");
        assert_eq!(alone[name].quality, quality, "{name}");
        assert_eq!(sprite.rect[2..], [192, 192], "{name}");
    }
}
