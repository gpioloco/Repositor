mod catalog;
mod ini;
mod inventory;
mod readers;
mod sources;
mod storage;
use anyhow::Result;
fn main() -> Result<()> {
    let context = catalog::Context::system()?;
    for record in inventory::scan(&context) {
        println!(
            "{:<14} {} entries",
            record.manager.name,
            record.remotes.len()
        );
    }
    Ok(())
}
