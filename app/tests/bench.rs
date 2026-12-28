use std::time::Instant;
use engine::render::MapRenderer;
use game::{Game, Scenario};

#[test]
fn bench_startup() {
    let t = Instant::now();
    let data = engine::data::load_map();
    eprintln!("load_map: {:?}", t.elapsed());
    let t = Instant::now();
    let game = Game::new_scenario(42, Scenario::Europe1939);
    eprintln!("Game::new_scenario: {:?}", t.elapsed());
    let t = Instant::now();
    let r = MapRenderer::new(&game.data);
    eprintln!("MapRenderer::new: {:?}", t.elapsed());
    let t = Instant::now();
    let mut r = r;
    r.rebuild_full(&game.data, &game.owner, &game.countries);
    eprintln!("rebuild_full: {:?}", t.elapsed());
}
