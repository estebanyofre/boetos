//! Expresiones y plantillas de un workflow, sobre `minijinja`.
//!
//! Hay dos formas, y el componente decide cuál espera cada parámetro:
//! - **plantilla**: texto con `{{ … }}` o `{% … %}` que se renderiza a texto
//!   (`"Tenés {{ trigger.value }} sin leer"`);
//! - **expresión**: una sola expresión sin llaves que se evalúa a un valor JSON
//!   (`trigger.value > trigger.previous`).
//!
//! Ambas corren con combustible limitado ([`FUEL`]) para que un bucle de
//! plantilla escrito por un modelo no cuelgue el motor, y con variables
//! indefinidas como error: `nodes.contar.output.unreadd` falla en vez de dar
//! vacío en silencio.
//!
//! Variables raíz permitidas: [`ROOTS`].

use std::collections::BTreeSet;

use minijinja::{Environment, UndefinedBehavior, value::Serde};
use serde::Deserialize;
use serde_json::Value;

/// Instrucciones de la máquina de plantillas que puede gastar una evaluación.
pub const FUEL: u64 = 50_000;
/// Largo máximo de un texto de expresión o plantilla.
pub const MAX_EXPR_LEN: usize = 4_000;
/// Nombres de primer nivel que una expresión puede leer.
pub const ROOTS: [&str; 7] = [
    "nodes", "inputs", "vars", "state", "trigger", "loop", "workflow",
];

/// Fallo al compilar o evaluar una expresión.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ExprError(pub String);

/// Motor de expresiones con los límites del proyecto. Es barato de crear y de
/// compartir por referencia.
pub struct Expressions {
    env: Environment<'static>,
}

impl Default for Expressions {
    fn default() -> Self {
        Self::new()
    }
}

impl Expressions {
    pub fn new() -> Self {
        let mut env = Environment::new();
        env.set_undefined_behavior(UndefinedBehavior::Strict);
        env.set_fuel(Some(FUEL));
        Self { env }
    }

    /// Compila una plantilla y devuelve las rutas que lee (`nodes.a.output.x`).
    ///
    /// # Errores
    /// Sintaxis inválida o texto más largo que [`MAX_EXPR_LEN`]. No ejecuta nada.
    pub fn check_template(&self, source: &str) -> Result<BTreeSet<String>, ExprError> {
        too_long(source)?;
        let template = self
            .env
            .template_from_str(source)
            .map_err(|e| ExprError(e.to_string()))?;
        Ok(template.undeclared_variables(true).into_iter().collect())
    }

    /// Compila una expresión y devuelve las rutas que lee.
    ///
    /// # Errores
    /// Sintaxis inválida o texto más largo que [`MAX_EXPR_LEN`]. No ejecuta nada.
    pub fn check_expression(&self, source: &str) -> Result<BTreeSet<String>, ExprError> {
        too_long(source)?;
        let expression = self
            .env
            .compile_expression(source)
            .map_err(|e| ExprError(e.to_string()))?;
        Ok(expression.undeclared_variables(true).into_iter().collect())
    }

    /// Renderiza una plantilla contra `context` (un objeto JSON con las raíces).
    ///
    /// # Errores
    /// Sintaxis inválida, variable indefinida o combustible agotado.
    pub fn render(&self, source: &str, context: &Value) -> Result<String, ExprError> {
        too_long(source)?;
        self.env
            .render_str(source, Serde(context))
            .map_err(|e| ExprError(e.to_string()))
    }

    /// Evalúa una expresión contra `context` y devuelve el valor como JSON.
    ///
    /// # Errores
    /// Sintaxis inválida, variable indefinida (también si es el resultado
    /// final), combustible agotado o un resultado que no se puede representar
    /// en JSON.
    pub fn eval(&self, source: &str, context: &Value) -> Result<Value, ExprError> {
        too_long(source)?;
        let expression = self
            .env
            .compile_expression(source)
            .map_err(|e| ExprError(e.to_string()))?;
        let value = expression
            .eval(Serde(context))
            .map_err(|e| ExprError(e.to_string()))?;
        // El modo estricto solo falla al *usar* un valor indefinido; si la
        // expresión lo devuelve tal cual (`nodes.a.output.campo_mal_escrito`)
        // saldría `null` en silencio, y un sondeo compararía `null` con `null`
        // para siempre. Mejor un error que diga qué pasó.
        if value.is_undefined() {
            return Err(ExprError(
                "la expresión da un valor indefinido: revisá que el campo exista".into(),
            ));
        }
        // En minijinja 3 un `Value` no implementa `Serialize`: sale por su
        // deserializador, que además rechaza lo que JSON no representa.
        Value::deserialize(value).map_err(|e| ExprError(e.to_string()))
    }
}

fn too_long(source: &str) -> Result<(), ExprError> {
    if source.chars().count() > MAX_EXPR_LEN {
        return Err(ExprError(format!(
            "la expresión supera {MAX_EXPR_LEN} caracteres"
        )));
    }
    Ok(())
}

/// ¿El texto es una plantilla (tiene `{{` o `{%`)?
pub fn is_template(text: &str) -> bool {
    text.contains("{{") || text.contains("{%")
}
