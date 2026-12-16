//! Платформонезависимое ядро: карты раскладок, детектор, словари,
//! текстовые операции, дифф правок, VK-карты, автозамена, хоткеи,
//! исключения, настройки, JSON.

pub mod ai;
pub mod autoreplace;
pub mod case;
pub mod detector;
pub mod exclusions;
pub mod hotkeys;
pub mod http;
pub mod json;
pub mod layout;
pub mod logging;
pub mod settings;
pub mod spellcheck;
pub mod spelling;
pub mod templates;
pub mod textops;
pub mod vk_map;
