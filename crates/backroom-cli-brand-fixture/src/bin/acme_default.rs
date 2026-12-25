//! `acme` with a default panel URL. The URL is the fixture's own: `BRAND_FIXTURE_DEFAULT_URL`
//! when set (a test's mock panel), else a static example. The library reads no such variable.

fn main() -> std::process::ExitCode {
    let url =
        std::env::var("BRAND_FIXTURE_DEFAULT_URL").unwrap_or_else(|_| "https://portal.example.com/admin".to_owned());
    backroom_cli::Brand::new("acme")
        .display_name("Acme")
        .version("1.2.3")
        .default_url(url)
        .run()
}
