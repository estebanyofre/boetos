//! Búsqueda de componentes: lo que usa el agente (y la paleta del editor) para
//! descubrir qué existe sin cargar el catálogo entero en el prompt.
//!
//! Es BM25 sobre cuatro campos con peso (tipo y título ×4, etiquetas ×3,
//! descripción ×1), con tildes plegadas, plurales simples y coincidencia por
//! raíz para que «avisar» encuentre «aviso» y «notificar» encuentre
//! «notificación». Es determinista (mismo catálogo y misma consulta, mismo
//! orden) y no usa red ni modelos.

use std::collections::{BTreeMap, BTreeSet};

use crate::catalog::{Catalog, Category, ComponentSpec, ComponentSummary};
use crate::model::split_kind;

/// Resultados por defecto si quien llama no pide un número.
pub const DEFAULT_LIMIT: usize = 8;
/// Tope de resultados por búsqueda.
pub const MAX_LIMIT: usize = 50;

const K1: f64 = 1.2;
const B: f64 = 0.75;
/// Peso de una coincidencia por raíz frente a una exacta.
const STEM_WEIGHT: f64 = 0.6;
const STOP: [&str; 24] = [
    "de", "del", "la", "el", "los", "las", "un", "una", "y", "o", "que", "en", "con", "por",
    "para", "me", "mi", "the", "an", "of", "to", "and", "or", "in",
];

/// Un resultado con su puntaje, para quien quiera mostrar o depurar el orden.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub component: ComponentSummary,
    pub score: f64,
}

/// Busca `query` en el catálogo.
///
/// Con `category` solo mira esa categoría. `limit` se acota a `1..=`[`MAX_LIMIT`].
/// Una consulta vacía no puntúa: devuelve la categoría (o todo) por orden de
/// tipo, útil para explorar. Con consulta, solo salen los que puntúan más de 0.
pub fn search(
    catalog: &Catalog,
    query: &str,
    category: Option<Category>,
    limit: usize,
) -> Vec<ComponentSummary> {
    search_scored(catalog, query, category, limit)
        .into_iter()
        .map(|hit| hit.component)
        .collect()
}

/// Igual que [`search`], con el puntaje de cada resultado.
pub fn search_scored(
    catalog: &Catalog,
    query: &str,
    category: Option<Category>,
    limit: usize,
) -> Vec<Hit> {
    let limit = limit.clamp(1, MAX_LIMIT);
    let specs: Vec<&ComponentSpec> = catalog
        .iter()
        .filter(|spec| category.is_none_or(|wanted| spec.category == wanted))
        .collect();
    let terms = tokens(query);

    if terms.is_empty() {
        return specs
            .into_iter()
            .take(limit)
            .map(|spec| Hit {
                component: spec.summary(),
                score: 0.0,
            })
            .collect();
    }

    let documents: Vec<Document> = specs.iter().map(|spec| Document::of(spec)).collect();
    let count = documents.len() as f64;
    let average = documents.iter().map(|doc| doc.length).sum::<f64>() / count.max(1.0);

    let mut hits: Vec<Hit> = Vec::new();
    for (spec, doc) in specs.iter().zip(&documents) {
        let mut score = 0.0;
        for term in &terms {
            let df = documents
                .iter()
                .filter(|other| other.matches(term) > 0.0)
                .count() as f64;
            if df == 0.0 {
                continue;
            }
            let idf = (1.0 + (count - df + 0.5) / (df + 0.5)).ln();
            let tf = doc.matches(term);
            if tf > 0.0 {
                score += idf * (tf * (K1 + 1.0)) / (tf + K1 * (1.0 - B + B * doc.length / average));
            }
        }
        if score > 0.0 {
            hits.push(Hit {
                component: spec.summary(),
                score,
            });
        }
    }
    hits.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.component.type_id.cmp(&b.component.type_id))
    });
    hits.truncate(limit);
    hits
}

/// Ficha completa de un componente.
///
/// `kind` es `tipo@versión` (esa versión) o `tipo` a secas (la última).
pub fn describe<'a>(catalog: &'a Catalog, kind: &str) -> Option<&'a ComponentSpec> {
    if kind.contains('@') {
        let (name, version) = split_kind(kind)?;
        catalog.get(name, version)
    } else {
        catalog.latest(kind)
    }
}

struct Document {
    /// Término → peso acumulado según el campo donde aparece.
    weights: BTreeMap<String, f64>,
    length: f64,
}

impl Document {
    fn of(spec: &ComponentSpec) -> Self {
        let mut weights: BTreeMap<String, f64> = BTreeMap::new();
        let mut length = 0.0;
        let mut add = |text: &str, weight: f64| {
            for term in tokens(text) {
                *weights.entry(term).or_default() += weight;
                length += weight;
            }
        };
        add(&spec.type_id, 4.0);
        add(&spec.title, 4.0);
        for tag in &spec.tags {
            add(tag, 3.0);
        }
        add(&spec.description, 1.0);
        Self { weights, length }
    }

    /// Peso del término en el documento: exacto, o por raíz con descuento.
    fn matches(&self, term: &str) -> f64 {
        if let Some(weight) = self.weights.get(term) {
            return *weight;
        }
        self.weights
            .iter()
            .filter(|(candidate, _)| shares_stem(term, candidate))
            .map(|(_, weight)| weight * STEM_WEIGHT)
            .fold(0.0, f64::max)
    }
}

/// ¿Comparten raíz? Prefijo común de al menos 4 letras que cubra el 70 % de la
/// palabra más corta (así «aviso» y «avisar» sí, «flow» y «flood» no).
fn shares_stem(a: &str, b: &str) -> bool {
    let common = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    let shortest = a.chars().count().min(b.chars().count());
    common >= 4 && common * 10 >= shortest * 7
}

/// Minúsculas, sin tildes, partido en palabras, sin palabras vacías y con
/// plurales simples recortados.
fn tokens(text: &str) -> Vec<String> {
    let folded: String = text.chars().map(fold).collect();
    folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 2 && !STOP.contains(word))
        .map(singular)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn fold(c: char) -> char {
    match c.to_lowercase().next().unwrap_or(c) {
        'á' | 'à' | 'ä' | 'â' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        'ñ' => 'n',
        other => other,
    }
}

fn singular(word: &str) -> String {
    let chars = word.chars().count();
    if chars > 4 && word.ends_with("es") && !word.ends_with("ies") {
        // «correos» queda en «correo»; «errores» en «error».
        word.trim_end_matches("es").to_owned()
    } else if chars > 3 && word.ends_with('s') && !word.ends_with("ss") {
        word[..word.len() - 1].to_owned()
    } else {
        word.to_owned()
    }
}
