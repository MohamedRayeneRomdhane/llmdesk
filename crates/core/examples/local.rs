//! Lists local models. `OLLAMA_HOST` picks the server.

fn main() {
    let gigabytes = |bytes: u64| bytes as f64 / f64::from(1 << 30);
    println!("graphics memory: {:.1} GB", gigabytes(llmdesk_core::hardware::graphics_memory().unwrap_or_default()));
    match llmdesk_core::ollama::Catalog::default().refresh() {
        Ok(models) => models.iter().for_each(|model| println!("{model:#?}")),
        Err(error) => println!("{error}"),
    }
}
