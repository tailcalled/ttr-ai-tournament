//! `Map` round-trips through its source form: Serialize projects back to the
//! asset-file shape, Deserialize re-runs the full validation.

mod common;

use common::*;
use ttr_engine::*;

#[test]
fn map_roundtrips_through_source_form() {
    for map in [test_map(), usa_map()] {
        let value = serde_json::to_value(&map).expect("map serializes");
        let map2: Map = serde_json::from_value(value.clone()).expect("serialized form validates");
        assert_eq!(
            serde_json::to_value(&map2).expect("map serializes"),
            value,
            "roundtrip is a fixed point"
        );
        assert_eq!(map.name, map2.name);
        assert_eq!(map.cities.len(), map2.cities.len());
        assert_eq!(map.tickets.len(), map2.tickets.len());
        for (r1, r2) in map.routes.iter().zip(&map2.routes) {
            assert_eq!((r1.from, r1.to, r1.length, r1.color), (r2.from, r2.to, r2.length, r2.color));
            assert_eq!(r1.double_with, r2.double_with, "double pairing recomputed identically");
        }
    }
}

#[test]
fn deserialize_rejects_invalid_maps() {
    let bad = r#"{"name":"x","cities":[{"id":"a","name":"A","x":0,"y":0}],
        "routes":[{"from":"a","to":"b","length":1,"color":"gray"}],"tickets":[]}"#;
    assert!(serde_json::from_str::<Map>(bad).is_err(), "unknown city must fail");
}
