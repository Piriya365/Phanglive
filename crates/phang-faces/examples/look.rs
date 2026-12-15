//! cargo run --release -p phang-faces --example look -- <models dir> <a.jpg>…
use phang_faces::{Engine, Picture, alike};
fn main() {
    let mut a = std::env::args().skip(1);
    let t = std::time::Instant::now();
    let e = Engine::load(std::path::Path::new(&a.next().unwrap())).unwrap();
    println!("load {:?}", t.elapsed());
    let mut first: Option<Vec<f32>> = None;
    for p in a {
        let t = std::time::Instant::now();
        let pic = Picture::from_jpeg(&std::fs::read(&p).unwrap()).unwrap();
        for f in e.detect(&pic, 30.0).unwrap() {
            let v = e.vector(&pic, &f).unwrap();
            let same = first.as_ref().map(|x| alike(x, &v));
            println!(
                "{p} {:.1} {:.1} {:.1} {:.1} {:.3} v0={:.4} v1={:.4} vs-first={same:?} {:?}",
                f.x,
                f.y,
                f.w,
                f.h,
                f.score,
                v[0],
                v[1],
                t.elapsed()
            );
            first.get_or_insert(v);
        }
    }
}
