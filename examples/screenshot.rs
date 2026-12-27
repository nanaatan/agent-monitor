//! Draw one screen of the real program as an SVG picture, for design review (no terminal window opens).
//! usage: cargo run --example screenshot -- STORE_DIR WIDTH HEIGHT health|now|tasks OUT.svg
//! The terminal's palette is approximated with named SVG colours; the glyphs and words are exactly what the program draws.
use agent_monitor::ui::{App, Page, View};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() != 5 {
        eprintln!("usage: screenshot STORE_DIR WIDTH HEIGHT health|now|tasks OUT.svg");
        std::process::exit(2);
    }
    let (w, h): (usize, usize) = (a[1].parse().expect("width"), a[2].parse().expect("height"));
    let mut app = App::load(a[0].clone().into(), true).expect("store");
    app.size = (w, h);
    app.view = match a[3].as_str() {
        "now" => View::Now,
        "tasks" => View::Tasks,
        _ => View::Health,
    };
    if let Some(p) = a[3].strip_prefix("page:") {
        let (kind, arg) = p.split_once(':').unwrap_or((p, ""));
        let id: u32 = arg.parse().unwrap_or(0);
        app.pages.push(match kind {
            "sessions" => Page::SessionsList,
            "hosts" => Page::HostsList,
            "events" => Page::EventLog,
            "schedule" => Page::Schedule,
            "proposed" => Page::Proposed,
            "config" => Page::Config,
            "provenance" => Page::Provenance,
            "indicator" => Page::Indicator(arg.into()),
            "session" => Page::Session(arg.into()),
            "harness" => Page::Harness(arg.into()),
            "host" => Page::Host(arg.into()),
            "task" => Page::Task(id),
            "chain" => Page::Chain(id),
            "chainmap" => Page::ChainMap(id),
            "chainindex" => Page::ChainIndex,
            "deliverable" => Page::Deliverable(id),
            "context" => Page::ContextPack(id),
            "history" => Page::TaskHistory(id),
            "ask" => Page::AskAct(id),
            _ => Page::TaskEditor(id),
        });
    }
    let lines = app.render(w, h);
    if a[4].ends_with(".txt") {
        let plain = |l: &String| {
            let mut s = String::new();
            let mut it = l.chars();
            while let Some(c) = it.next() {
                if c == '\x1b' {
                    for d in it.by_ref() {
                        if d == 'm' {
                            break;
                        }
                    }
                } else {
                    s.push(c);
                }
            }
            s
        };
        std::fs::write(&a[4], lines.iter().map(plain).collect::<Vec<_>>().join("\n")).expect("write txt");
        return;
    }
    let (cw, ch) = (9.6, 20.0);
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\" font-family=\"monospace\" font-size=\"16\">\n<rect width=\"100%\" height=\"100%\" fill=\"black\"/>\n",
        cw * w as f64 + 20.0,
        ch * h as f64 + 20.0
    );
    for (row, line) in lines.iter().enumerate() {
        let (mut fill, mut bold, mut rev) = ("lightgray", false, false);
        let mut col = 0usize;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                let mut code = String::new();
                chars.next();
                for d in chars.by_ref() {
                    if d == 'm' {
                        break;
                    }
                    code.push(d);
                }
                for p in code.split(';') {
                    match p {
                        "0" | "" => (fill, bold, rev) = ("lightgray", false, false),
                        "1" => bold = true,
                        "7" => rev = true,
                        "90" => fill = "gray",
                        "31" => fill = "tomato",
                        "32" => fill = "limegreen",
                        "33" => fill = "gold",
                        "34" => fill = "cornflowerblue",
                        "35" => fill = "orchid",
                        "36" => fill = "turquoise",
                        _ => {}
                    }
                }
                continue;
            }
            let (x, y) = (10.0 + cw * col as f64, 10.0 + ch * row as f64);
            if rev {
                svg.push_str(&format!("<rect x=\"{x}\" y=\"{}\" width=\"{cw}\" height=\"{ch}\" fill=\"dimgray\"/>\n", y));
            }
            if c != ' ' {
                let c = match c {
                    '<' => "&lt;".to_string(),
                    '&' => "&amp;".to_string(),
                    o => o.to_string(),
                };
                svg.push_str(&format!("<text x=\"{x}\" y=\"{}\" fill=\"{fill}\"{}>{c}</text>\n", y + 15.0, if bold { " font-weight=\"bold\"" } else { "" }));
            }
            col += 1;
        }
    }
    svg.push_str("</svg>\n");
    std::fs::write(&a[4], svg).expect("write svg");
}
