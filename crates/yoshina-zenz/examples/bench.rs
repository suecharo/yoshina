//! model の計算の時間を測る。token を 1 つ進める時間と、logits を作る時間を表示する。

use std::time::Instant;

use yoshina_zenz::gguf::Gguf;
use yoshina_zenz::network::Network;

fn main() {
    let path = std::env::args()
        .nth(1)
        .map_or_else(yoshina_zenz::default_model_path, Into::into);
    let started = Instant::now();
    let gguf = Gguf::open(&path).expect("GGUF の file を読めない");
    let network = Network::load(&gguf).expect("model を読めない");
    println!(
        "読み込み: {:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );

    let rounds = 20;
    let tokens = 100u32;
    let mut logits = vec![0.0f32; network.vocab_size()];
    for with_logits in [false, true] {
        let started = Instant::now();
        for round in 0..rounds {
            let mut state = network.new_state();
            for i in 0..tokens {
                let token = 300 + (i * 37 + round) % 3000;
                network.step(&mut state, token, with_logits.then_some(&mut logits[..]));
            }
        }
        let per_token = started.elapsed().as_secs_f64() * 1e6 / f64::from(rounds * tokens);
        println!(
            "token を 1 つ進める（logits {}）: {per_token:.0} µs",
            if with_logits { "あり" } else { "なし" }
        );
    }
}
