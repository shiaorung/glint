//! A soft top edge: its curve, and the CPU renderer fading a run of
//! items toward it while what is outside the run stays whole.

use glint_core::tokens::{Theme, Tokens};
use glint_ui::scene::{Edge, Fade, Ink, Item, Rect, Scene};
use glint_ui::sheet::raster;
use tiny_skia::{Pixmap, Transform};

#[test]
fn the_edge_hides_above_its_top_keeps_below_its_foot_and_eases_between() {
    let e = Edge {
        top: 10.0,
        bottom: 50.0,
        strength: 1.0,
    };
    assert_eq!(e.alpha(0.0), 0.0);
    assert_eq!(e.alpha(10.0), 0.0);
    assert_eq!(e.alpha(50.0), 1.0);
    assert_eq!(e.alpha(90.0), 1.0);
    assert!((e.alpha(30.0) - 0.5).abs() < 1e-12);
    let mut last = 0.0;
    for y in 0..60 {
        let a = e.alpha(f64::from(y));
        assert!(a >= last, "it only grows down the stage");
        last = a;
    }
    // Coming in: at half strength, half of what is past the top still shows.
    let half = Edge { strength: 0.5, ..e };
    assert!((half.alpha(0.0) - 0.5).abs() < 1e-12);
    assert_eq!(half.alpha(60.0), 1.0);
    // No strength, no edge.
    assert_eq!(Edge { strength: 0.0, ..e }.alpha(0.0), 1.0);
}

#[test]
fn the_cpu_renderer_fades_the_run_and_nothing_else() {
    let tokens = Tokens::builtin();
    let fill = |x: f64| Item::Fill {
        id: "fill",
        rect: Rect::new(x, 0.0, 20.0, 60.0),
        radius: 0.0,
        ink: Ink::Primary,
        opacity: 1.0,
        stroke: 0.0,
        turn: None,
    };
    let mut scene = Scene::new(40.0, 60.0, vec![fill(0.0), fill(20.0)]);
    scene.fades.push(Fade {
        from: 1,
        to: 2,
        edge: Edge {
            top: 10.0,
            bottom: 50.0,
            strength: 1.0,
        },
    });
    let mut pixmap = Pixmap::new(40, 60).expect("pixmap");
    raster::draw_items(
        &mut pixmap,
        &scene,
        &tokens,
        Theme::Dark,
        Transform::identity(),
    );
    let alpha = |x: u32, y: u32| pixmap.pixel(x, y).expect("in the pixmap").alpha();
    let whole = alpha(10, 55);
    assert!(whole > 0);
    // Outside the run: whole all the way up.
    assert_eq!(alpha(10, 2), whole);
    assert_eq!(alpha(10, 30), whole);
    // In it: gone past the top, whole past the foot, about half between.
    assert_eq!(alpha(30, 2), 0);
    assert_eq!(alpha(30, 55), whole);
    let mid = f64::from(alpha(30, 30)) / f64::from(whole);
    assert!((mid - 0.5).abs() < 0.03, "{mid}");
}
