use std::path::Path;

use content::load;

/// The minimap has the picture of whatever map the player is on.
#[test]
fn every_map_has_its_ground() {
    let bundle = load(Path::new("../data")).unwrap();
    assert!(bundle.grounds.keys().eq(bundle.maps.keys()));
    let mut bytes = 0;
    for (name, ground) in &bundle.grounds {
        let picture = image::load_from_memory(&ground.picture).unwrap();
        let picture = picture.into_rgba8();
        let size = bundle.maps[name].size * u32::from(ground.per_tile);
        assert_eq!(picture.dimensions(), size.into(), "{name}");
        if name == "arena" {
            // The rug.
            let [r, _, b, _] = picture.get_pixel(size.x / 2, size.y / 2).0;
            assert!(b > r, "red {r}, blue {b}");
        }
        bytes += ground.picture.len();
    }
    assert!(bytes <= 100_000, "{bytes} bytes");
}
