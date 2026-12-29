//! Mesures système partagées par le moniteur et la page « Moniteur » des réglages.
pub mod fdinfo;
pub mod probe;

use slint::{Model, ModelRc, VecModel};

/// Met à jour sur place les seules lignes qui ont changé : Slint ne redessine qu'elles. Remplacer
/// le modèle à chaque relevé ferait repeindre toute la fenêtre chaque seconde.
pub fn refresh<T: Clone + PartialEq + 'static>(model: ModelRc<T>, rows: Vec<T>) -> ModelRc<T> {
    if model.row_count() != rows.len() {
        return ModelRc::new(VecModel::from(rows));
    }
    for (i, new) in rows.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&new) {
            model.set_row_data(i, new);
        }
    }
    model
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_updated_in_place() {
        let first = refresh(ModelRc::default(), vec![1, 2]);
        let next = refresh(first.clone(), vec![1, 3]);
        // Même modèle (les éléments à l'écran restent), valeurs à jour.
        assert!(first == next);
        assert_eq!(next.iter().collect::<Vec<_>>(), [1, 3]);
        // Nombre de lignes différent (GPU ou disque branché) : nouveau modèle.
        assert_eq!(refresh(next, vec![4]).row_count(), 1);
    }
}
