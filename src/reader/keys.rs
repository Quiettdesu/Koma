//! Atajos del lector que se pueden cambiar. Las flechas, AvPág/RePág, Espacio,
//! Inicio, Fin, Esc, F11 y el zoom son fijos.

use std::collections::BTreeMap;

use eframe::egui::{self, Context, Key};

use crate::core::settings::Language;

macro_rules! actions {
    ($($name:ident: $id:literal, $key:ident, $es:literal, $en:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Action { $($name),* }

        impl Action {
            pub const ALL: &[Action] = &[$(Action::$name),*];

            /// Nombre en `settings.json`.
            fn id(self) -> &'static str {
                match self { $(Action::$name => $id),* }
            }

            fn default_key(self) -> Key {
                match self { $(Action::$name => Key::$key),* }
            }

            pub fn label(self, lang: Language) -> &'static str {
                match self { $(Action::$name => lang.pick($es, $en)),* }
            }
        }
    };
}

actions! {
    Down: "down", J, "Bajar o avanzar", "Down or forward";
    Up: "up", K, "Subir o retroceder", "Up or back";
    NextChapter: "next_chapter", N, "Capítulo siguiente", "Next chapter";
    PreviousChapter: "previous_chapter", P, "Capítulo anterior", "Previous chapter";
    Fullscreen: "fullscreen", F, "Pantalla completa", "Full screen";
    Pin: "pin_controls", H, "Fijar controles", "Keep controls visible";
    Auto: "auto", A, "Avance automático", "Automatic scrolling";
    Slower: "slower", Comma, "Avance más lento", "Slower scrolling";
    Faster: "faster", Period, "Avance más rápido", "Faster scrolling";
    Crop: "crop", C, "Recortar bordes", "Crop borders";
    Filter: "filter", B, "Cambiar filtro nocturno", "Change night filter";
    Paged: "paged", M, "Continuo o paginado", "Continuous or paged";
    Shift: "shift_pages", O, "Correr doble página", "Shift double page";
    Mark: "bookmark", D, "Marcar la página", "Bookmark this page";
    Marks: "bookmarks", L, "Ver marcadores", "Show bookmarks";
}

/// Teclas con un uso fijo: no se pueden asignar a otra cosa.
const RESERVED: [Key; 17] = [
    Key::ArrowUp,
    Key::ArrowDown,
    Key::ArrowLeft,
    Key::ArrowRight,
    Key::PageUp,
    Key::PageDown,
    Key::Home,
    Key::End,
    Key::Space,
    Key::Escape,
    Key::F11,
    Key::Tab,
    Key::Plus,
    Key::Equals,
    Key::Minus,
    Key::Num0,
    Key::Questionmark,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keys([Key; Action::ALL.len()]);

impl Default for Keys {
    fn default() -> Self {
        Self(std::array::from_fn(|index| {
            Action::ALL[index].default_key()
        }))
    }
}

impl Keys {
    /// Lo guardado; un nombre desconocido o reservado deja la tecla original.
    pub fn from_settings(saved: &BTreeMap<String, String>) -> Self {
        let mut keys = Self::default();
        for &action in Action::ALL {
            if let Some(key) = saved.get(action.id()).and_then(|name| Key::from_name(name))
                && !RESERVED.contains(&key)
            {
                keys.0[action as usize] = key;
            }
        }
        keys
    }

    /// Solo lo que difiere del original.
    pub fn to_settings(self) -> BTreeMap<String, String> {
        Action::ALL
            .iter()
            .filter(|&&action| self.get(action) != action.default_key())
            .map(|&action| (action.id().to_owned(), self.get(action).name().to_owned()))
            .collect()
    }

    pub fn get(&self, action: Action) -> Key {
        self.0[action as usize]
    }

    /// Asigna `key`; si otra acción la usaba, se queda con la anterior de esta.
    /// `false` si la tecla es fija.
    pub fn assign(&mut self, action: Action, key: Key) -> bool {
        if RESERVED.contains(&key) {
            return false;
        }
        let previous = self.get(action);
        for slot in &mut self.0 {
            if *slot == key {
                *slot = previous;
            }
        }
        self.0[action as usize] = key;
        true
    }

    /// Consume la pulsación de la acción en este frame.
    pub fn pressed(&self, ctx: &Context, action: Action) -> bool {
        ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, self.get(action)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assigning_swaps_and_survives_saving() {
        let mut keys = Keys::default();
        assert!(keys.to_settings().is_empty());
        assert!(keys.assign(Action::Down, Key::K));
        assert_eq!(keys.get(Action::Up), Key::J);
        assert!(!keys.assign(Action::Down, Key::Escape));
        assert_eq!(Keys::from_settings(&keys.to_settings()), keys);
        let broken = BTreeMap::from([("down".to_owned(), "nada".to_owned())]);
        assert_eq!(Keys::from_settings(&broken), Keys::default());
    }
}
