//! Frost: the CPU renderer draws the blurred backdrop under it, so a
//! hard edge in the backdrop goes soft inside it and stays hard outside it; at no
//! strength it draws nothing, and with no backdrop (the overlay) nothing.

use glint_core::tokens::{Theme, Tokens};
use glint_ui::scene::{Ink, Item, Rect, Scene};
use glint_ui::sheet::raster;
use tiny_skia::{Pixmap, Transform};

const W: u32 = 240;
const H: u32 = 120;

/// The backdrop: its left half bright, its right half the sky; frost over the top
/// half's middle at `opacity`.
fn scene(opacity: f64) -> Scene {
    let mut scene = Scene::new(f64::from(W), f64::from(H), Vec::new());
    scene.backdrop.push(Item::Fill {
        id: "bright half",
        rect: Rect::new(0.0, 0.0, f64::from(W) / 2.0, f64::from(H)),
        radius: 0.0,
        ink: Ink::Primary,
        opacity: 1.0,
        stroke: 0.0,
        turn: None,
    });
    scene.items.push(Item::Frost {
        id: "frost",
        rect: Rect::new(40.0, 0.0, 160.0, 60.0),
        radius: 0.0,
        opacity,
    });
    scene
}

fn draw(scene: &Scene) -> Pixmap {
    let tokens = Tokens::builtin();
    let mut pixmap = Pixmap::new(W, H).expect("pixmap");
    raster::draw_scene(
        &mut pixmap,
        scene,
        &tokens,
        Theme::Dark,
        Transform::identity(),
    );
    pixmap
}

fn red(p: &Pixmap, x: u32, y: u32) -> i32 {
    i32::from(p.pixel(x, y).expect("in the pixmap").demultiply().red())
}

#[test]
fn frost_softens_the_backdrop_under_it_and_nothing_else() {
    let sharp = draw(&scene(0.0));
    let frosted = draw(&scene(1.0));
    let edge = W / 2;
    // Without frost the edge is hard: a step from one pixel to the next.
    let step = red(&sharp, edge - 1, 30) - red(&sharp, edge, 30);
    assert!(step > 100, "{step}");
    // Under it, it is soft: the two sides come toward each other.
    let soft = red(&frosted, edge - 1, 30) - red(&frosted, edge, 30);
    assert!(soft.abs() < step / 4, "{soft} of {step}");
    // Below it the backdrop is as it was.
    assert_eq!(red(&frosted, edge - 1, 90), red(&sharp, edge - 1, 90));
    assert_eq!(red(&frosted, edge, 90), red(&sharp, edge, 90));
    // At half strength, between the two.
    let half = draw(&scene(0.5));
    let mid = red(&half, edge - 1, 30);
    let (a, b) = (red(&sharp, edge - 1, 30), red(&frosted, edge - 1, 30));
    assert!(
        mid < a.max(b) && mid > a.min(b),
        "{mid} between {a} and {b}"
    );
}

#[test]
fn without_a_backdrop_frost_draws_nothing() {
    let tokens = Tokens::builtin();
    let mut pixmap = Pixmap::new(W, H).expect("pixmap");
    raster::draw_items(
        &mut pixmap,
        &scene(1.0),
        &tokens,
        Theme::Dark,
        Transform::identity(),
    );
    assert!(pixmap.pixels().iter().all(|p| p.alpha() == 0));
}
