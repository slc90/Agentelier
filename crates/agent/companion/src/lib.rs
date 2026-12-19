#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod feed;
mod inbox;

pub use feed::{Batch, Feed, Signal};
pub use inbox::{Delivery, Event, Inbox, identifier};
use serde::{Deserialize, Deserializer, de::IntoDeserializer};

// Serde also accepts objects such as {"urgent":null} for unit variants.
// Only a string may select a delivery route or a subscription option.
pub fn string_tag<'de, D, T>(input: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(String::deserialize(input)?.into_deserializer())
}
