//! Renders the launch posts: `cargo run --bin launch_posts -- <channel> <out_dir>`

use std::{error::Error, fs, path::PathBuf};

use telegram_bot::features::{
    job_processor::domain::Category,
    social::{
        app::ports::CardRenderer,
        domain::{Card, CardSize},
        infra::card_renderer::{
            BLACK, BOLD, Fit, INK, MEDIUM, Page, Side, SvgCardRenderer, WHITE, YELLOW, accent,
            kurdish_digits,
        },
    },
};

const ON_TELEGRAM: &str = "لە تێلیگرام";

enum Slide {
    /// A large heading and one supporting sentence.
    Poster {
        category: Category,
        heading: &'static str,
        below: &'static str,
    },
    /// Every profession the channel has.
    Professions,
    /// Shows what to tap.
    Tap,
    /// Professions next to their tags.
    Tags,
    /// What an employer has to send.
    Checklist,
    FollowUs,
}

fn posts() -> [(&'static str, Vec<Slide>); 4] {
    [
        (
            "1-intro",
            vec![
                Slide::Poster {
                    category: Category::Accounting,
                    heading: "هەلی کار لە هەولێر و سلێمانی",
                    below: "ڕێکخراو بەپێی پیشە",
                },
                Slide::Professions,
                Slide::FollowUs,
            ],
        ),
        (
            "2-how-it-works",
            vec![
                Slide::Poster {
                    category: Category::Engineering,
                    heading: "تەنها کاری پیشەکەی خۆت ببینە",
                    below: "چیتر بەناو هەموو پۆستەکاندا مەگەڕێ",
                },
                Slide::Tap,
                Slide::Tags,
            ],
        ),
        (
            "3-employers",
            vec![
                Slide::Poster {
                    category: Category::Marketing,
                    heading: "بەدوای کارمەنددا دەگەڕێیت؟",
                    below: "هەلی کارەکەت بنێرە، بەخۆڕایی بڵاوی دەکەینەوە",
                },
                Slide::Checklist,
            ],
        ),
        (
            "4-tag-a-friend",
            vec![
                Slide::Poster {
                    category: Category::Design,
                    heading: "کەسێک دەناسیت بەدوای کاردا بگەڕێت؟",
                    below: "تاگی بکە یان ئەم پۆستەی بۆ بنێرە",
                },
                Slide::FollowUs,
            ],
        ),
    ]
}

fn render(
    renderer: &SvgCardRenderer,
    slide: &Slide,
    size: CardSize,
) -> Result<Vec<u8>, Box<dyn Error + Send + Sync>> {
    match slide {
        Slide::Poster {
            category,
            heading,
            below,
        } => renderer.draw(size, accent(*category), |page| {
            page.poster(heading, below);
            page.footer(ON_TELEGRAM, accent(*category));
        }),
        Slide::Professions => renderer.draw(size, INK, professions),
        Slide::Tap => renderer.draw(size, accent(Category::Engineering), tap),
        Slide::Tags => renderer.draw(size, accent(Category::Engineering), tags),
        Slide::Checklist => renderer.draw(size, accent(Category::Marketing), checklist),
        Slide::FollowUs => renderer.render(&Card::FollowUs, size),
    }
}

/// Text settings for a heading above other content.
fn heading(page: &Page, height: f32, max_size: f32) -> Fit {
    Fit {
        weight: BLACK,
        width: page.area.width(),
        height,
        max_size,
        min_size: 50.0,
        max_lines: 3,
        leading: 1.25,
        balance: true,
    }
}

/// Puts each name in the first row with room for it, longest names first.
fn pack(page: &Page, size: f32) -> Vec<Vec<(Category, f32)>> {
    let gap = size * 0.45;
    let mut names = Category::ALL.map(|c| (c, page.text_width(c.kurdish(), BLACK, size)));
    names.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut rows: Vec<Vec<(Category, f32)>> = Vec::new();
    for name in names {
        let room = |row: &&mut Vec<(Category, f32)>| {
            let used: f32 = row.iter().map(|(_, width)| width + gap).sum();
            used + name.1 <= page.area.width()
        };
        match rows.iter_mut().find(room) {
            Some(row) => row.push(name),
            None => rows.push(vec![name]),
        }
    }
    rows
}

/// A wall of names, each in its own colour, as large as fits.
fn professions(page: &mut Page) {
    let area = page.area;
    let title = page.fit("پیشەکەت لێرەیە؟", heading(page, 190.0, 150.0));
    let top = page.block(&title, area.right, area.top - 20.0, WHITE) + 10.0;
    let height = area.bottom - top;

    let mut size = 120.0;
    let mut rows = pack(page, size);
    while rows.len() as f32 * size * 1.3 > height {
        size -= 1.0;
        rows = pack(page, size);
    }

    let line = height / rows.len() as f32;
    for (i, row) in rows.iter().enumerate() {
        // Space the names out so both edges line up.
        let widths: f32 = row.iter().map(|(_, width)| width).sum();
        let gap = (area.width() - widths) / (row.len().max(2) - 1) as f32;
        let baseline = top + line * i as f32 + line / 2.0 + size * 0.27;
        let mut x = area.right;
        for (category, width) in row {
            let name = category.kurdish();
            page.line(
                name,
                BLACK,
                size,
                accent(*category),
                (x, baseline),
                Side::Right,
            );
            x -= width + gap;
        }
    }
    page.footer(ON_TELEGRAM, YELLOW);
}

fn tap(page: &mut Page) {
    let area = page.area;
    let label_height = 230.0;
    let label = area.bottom - label_height - 90.0;
    page.hash(label, 860.0, WHITE);
    let title = page.fit(
        "کلیک لە هاشتاگی پیشەکەت بکە",
        heading(page, label - area.top - 40.0, 210.0),
    );
    page.block(&title, area.right, label - 40.0 - title.height(), INK);

    page.rect(0.0, label, page.width(), label_height, INK);
    let tag = "#Accounting";
    let size = 100.0 * (area.width() - 230.0) / page.text_width(tag, BLACK, 100.0);
    let middle = label + label_height / 2.0;
    let colour = accent(Category::Engineering);
    page.line(
        tag,
        BLACK,
        size,
        colour,
        (area.left, middle + size * 0.34),
        Side::Left,
    );
    // A fingertip.
    for (radius, width) in [(42.0, 16.0), (84.0, 8.0)] {
        page.circle(area.right - 88.0, middle, radius, WHITE, width);
    }
    page.footer(ON_TELEGRAM, colour);
}

fn tags(page: &mut Page) {
    const SHOWN: [Category; 9] = [
        Category::Accounting,
        Category::Engineering,
        Category::Marketing,
        Category::Design,
        Category::Sales,
        Category::Medical,
        Category::Teaching,
        Category::Driver,
        Category::Admin,
    ];
    let area = page.area;
    let row = area.height() / (SHOWN.len() + 1) as f32;
    let size = 58.0;
    for (i, category) in SHOWN.iter().enumerate() {
        let baseline = area.top + row * i as f32 + row / 2.0 + size * 0.2;
        let tag = format!("#{}", category.tag());
        page.line(
            category.kurdish(),
            BLACK,
            size,
            INK,
            (area.right, baseline),
            Side::Right,
        );
        page.line(&tag, BOLD, size, INK, (area.left, baseline), Side::Left);
        page.rule(area.top + row * (i + 1) as f32 - Page::RULE);
    }
    let rest = Category::ALL.len() - SHOWN.len();
    let more = format!("و {} پیشەی تر", kurdish_digits(rest));
    let baseline = area.bottom - row / 2.0 + size * 0.2;
    page.line(&more, BLACK, size, INK, (area.right, baseline), Side::Right);
    page.footer(ON_TELEGRAM, accent(Category::Engineering));
}

fn checklist(page: &mut Page) {
    const ITEMS: [&str; 4] = [
        "ناوی کارەکە و کۆمپانیاکە",
        "شار و شوێنی کار",
        "مووچە، ئەگەر دیارە",
        "ژمارە یان ئیمەیڵ بۆ پەیوەندی",
    ];
    let area = page.area;
    let title = page.fit("ئەمانەمان بۆ بنێرە", heading(page, 380.0, 190.0));
    let rule = area.top + title.height().max(260.0) + 10.0;
    page.hash(rule, 620.0, WHITE);
    page.block(&title, area.right, rule - 24.0 - title.height(), INK);

    let row = (area.bottom - rule) / ITEMS.len() as f32;
    for (i, item) in ITEMS.iter().enumerate() {
        let y = rule + row * i as f32;
        page.rule(y);
        let text = page.fit(
            item,
            Fit {
                weight: MEDIUM,
                max_lines: 1,
                ..heading(page, row, 74.0)
            },
        );
        page.block(&text, area.right, y + (row - text.height()) / 2.0, INK);
    }
    page.footer(ON_TELEGRAM, accent(Category::Marketing));
}

fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    let mut args = std::env::args().skip(1);
    let (Some(channel), Some(out_dir)) = (args.next(), args.next()) else {
        return Err("usage: launch_posts <channel> <out_dir>".into());
    };
    let renderer = SvgCardRenderer::new(&channel)?;
    let out_dir = PathBuf::from(out_dir);
    for (name, slides) in posts() {
        for (size, folder) in [(CardSize::Feed, "feed"), (CardSize::Tall, "tall")] {
            let dir = out_dir.join(name).join(folder);
            fs::create_dir_all(&dir)?;
            for (i, slide) in slides.iter().enumerate() {
                let path = dir.join(format!("{}.jpg", i + 1));
                fs::write(&path, render(&renderer, slide, size)?)?;
                println!("{}", path.display());
            }
        }
    }
    Ok(())
}
