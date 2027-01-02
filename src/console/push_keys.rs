use laravel::console::{Console, command};

/// Make the two keys that let this server knock on phones. They are shown once and saved nowhere.
#[command("push:keys")]
pub async fn make(console: &mut Console) -> laravel::Result<()> {
    let (public, private) = crate::push::new_keys()?;
    console.line(format!("WEB_PUSH_PUBLIC_KEY={public}"));
    console.line(format!("WEB_PUSH_PRIVATE_KEY={private}"));
    Ok(())
}
