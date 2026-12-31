//! Historial de Atrás y Adelante, como el de un navegador.

/// Lugares visitados. No sabe qué es un lugar: la app lo observa en cada frame.
#[derive(Debug)]
pub struct History<T> {
    back: Vec<T>,
    forward: Vec<T>,
    current: Option<T>,
    /// Se está volviendo a un lugar: lo próximo que se vea lo reemplaza.
    restoring: bool,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        Self {
            back: Vec::new(),
            forward: Vec::new(),
            current: None,
            restoring: false,
        }
    }
}

const LIMIT: usize = 100;

impl<T: Clone + PartialEq> History<T> {
    pub fn observe(&mut self, place: T) {
        // Dos lugares iguales pueden diferir en detalles: queda el último.
        let same = self.current.as_ref() == Some(&place);
        if let Some(previous) = self.current.replace(place)
            && !same
            && !self.restoring
        {
            self.back.push(previous);
            self.forward.clear();
            if self.back.len() > LIMIT {
                self.back.remove(0);
            }
        }
        self.restoring = false;
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub fn back(&mut self) -> Option<T> {
        let place = self.back.pop()?;
        self.forward.extend(self.current.replace(place.clone()));
        self.restoring = true;
        Some(place)
    }

    pub fn forward(&mut self) -> Option<T> {
        let place = self.forward.pop()?;
        self.back.extend(self.current.replace(place.clone()));
        self.restoring = true;
        Some(place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_back_and_forward_and_a_new_place_drops_the_future() {
        let mut history = History::default();
        for place in [1, 2, 2, 3] {
            history.observe(place);
        }
        assert_eq!(history.back(), Some(2));
        history.observe(2);
        assert_eq!(history.back(), Some(1));
        history.observe(1);
        assert!(!history.can_go_back());
        assert_eq!(history.forward(), Some(2));
        history.observe(2);
        assert!(history.can_go_forward());
        history.observe(9);
        assert!(!history.can_go_forward());
        assert_eq!(history.back(), Some(2));
    }

    #[test]
    fn a_failed_restore_replaces_the_place_instead_of_adding_one() {
        let mut history = History::default();
        history.observe(1);
        history.observe(2);
        history.back();
        history.observe(7);
        assert!(history.can_go_forward());
        assert!(!history.can_go_back());
    }
}
