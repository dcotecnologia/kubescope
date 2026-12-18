//! A tiny extension: it adds a command to the command line and tells the app
//! when it is unloaded.

use std::sync::Arc;

use kubescope_sdk::context::Context;

fn start(context: Arc<dyn Context>) -> Result<(), String> {
    if context.settings().get("fail").is_some() {
        return Err("it was told to fail\nsecond line".into());
    }
    context
        .add_cli_command("probe", Arc::new(|args| i32::try_from(args.len()).unwrap_or(-1)))
        .map_err(|e| e.to_string())?;
    context.on_unload(Arc::new(|| {}));
    Ok(())
}

kubescope_sdk::export_extension!(activate, start);
