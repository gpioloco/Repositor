mod catalog;
use anyhow::Result;
fn main() -> Result<()> {
    let context = catalog::Context::system()?;
    for manager in catalog::MANAGERS {
        if let Some(bin) = manager.bins.iter().find_map(|b| context.program(b)) {
            println!("{:<14} {}", manager.name, context.short(&bin));
        }
    }
    Ok(())
}
