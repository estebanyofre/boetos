//! Delegación interna sobre datos ya preparados. Una concesión representa la
//! identidad del grupo en RAM, nunca una ruta del diff ni acceso al disco.
use std::time::Duration;

use async_trait::async_trait;
use boetos_provider::{
    AgentCall, AgentExecutor, CancellationToken, ProviderError, ReviewDraft, ReviewPlan,
};
use boetos_review::ReviewGroup;

/// Presupuesto por despacho. El servicio además limita el intento completo.
const CALL_LIMIT: Duration = Duration::from_secs(120);

/// Permisos de una única ejecución. El índice solicitado debe corresponder al
/// objeto exacto que se mostró al usuario, incluso en la reparación. El agente
/// no recibe herramientas, rutas locales ni una interfaz para cambiar destino.
pub(super) struct SupervisedReviews<'a> {
    approved: &'a [ReviewGroup],
    call_limit: Duration,
}

impl<'a> SupervisedReviews<'a> {
    /// Toma prestada la selección de un plan consumido tras confirmar el destino.
    /// El préstamo mantiene vivos e inmutables los grupos durante la ejecución.
    pub(super) fn approved(plan: &'a ReviewPlan) -> Self {
        Self {
            approved: plan.prepared().groups(),
            call_limit: CALL_LIMIT,
        }
    }
}

#[async_trait]
impl AgentExecutor for SupervisedReviews<'_> {
    /// Ejecuta una única llamada de lectura del grupo autorizado. La cancelación
    /// del padre, la pérdida del futuro y el vencimiento detienen al hijo; una
    /// petición ajena al plan se rechaza antes de contactar al proveedor.
    async fn execute(
        &self,
        call: AgentCall<'_>,
        parent: &CancellationToken,
        emit: &mut (dyn for<'s> FnMut(&'s str) + Send),
    ) -> Result<ReviewDraft, ProviderError> {
        if !self
            .approved
            .get(call.index())
            .is_some_and(|group| std::ptr::eq(group, call.group()))
        {
            return Err(ProviderError::ContentRejected);
        }
        let child = parent.child_token();
        let _stop = child.clone().drop_guard();
        tokio::time::timeout(self.call_limit, call.send(&child, emit))
            .await
            .map_err(|_| ProviderError::ProviderTimeout)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use boetos_provider::{
        ModelProvider, PROMPT_VERSION, ProviderInfo, RecordedProvider, ReviewConfig,
        ReviewCoordinator, ReviewError, ReviewInput,
    };
    use boetos_review::Language;
    use std::sync::Arc;
    use tokio::sync::mpsc;

    /// Proveedor que ignora la cancelación. Permite distinguir soltar la
    /// llamada activa de esperar a que el transporte decida finalizarla.
    struct BlockingProvider {
        info: ProviderInfo,
        started: mpsc::UnboundedSender<CancellationToken>,
    }

    #[async_trait]
    impl ModelProvider for BlockingProvider {
        fn info(&self) -> &ProviderInfo {
            &self.info
        }

        async fn review(
            &self,
            input: ReviewInput<'_>,
            cancel: &CancellationToken,
            _: &mut (dyn for<'s> FnMut(&'s str) + Send),
        ) -> Result<ReviewDraft, ProviderError> {
            assert!(input.prepared_diff.contains("one.txt"));
            assert!(!input.prepared_diff.contains("two.txt"));
            self.started.send(cancel.clone()).unwrap();
            std::future::pending().await
        }
    }

    fn fixture() -> (
        ReviewCoordinator,
        String,
        mpsc::UnboundedReceiver<CancellationToken>,
    ) {
        let (started, receiver) = mpsc::unbounded_channel();
        let recording =
            RecordedProvider::from_sequence("offline", 10_000, PROMPT_VERSION, vec![]).unwrap();
        let provider = Arc::new(BlockingProvider {
            info: recording.info().clone(),
            started,
        });
        let patch = ["one.txt", "two.txt"].map(|name| format!(
            "diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}\n@@ -1 +1 @@\n-old\n+{}\n",
            "new ".repeat(550)
        )).concat();
        (
            ReviewCoordinator::new(provider, ReviewConfig::new(Language::English)),
            patch,
            receiver,
        )
    }

    #[tokio::test]
    async fn rejects_excessive_fanout_before_registering_or_sending() {
        use super::super::{MAX_REVIEW_GROUPS, RegisterError, ReviewExecutor};
        let (coordinator, _, mut started) = fixture();
        let executor = ReviewExecutor::default();
        let mut patch = String::new();
        for i in 0..=MAX_REVIEW_GROUPS {
            patch.push_str(&format!(
                "diff --git a/{i}.txt b/{i}.txt\n--- a/{i}.txt\n+++ b/{i}.txt\n@@ -1 +1 @@\n-old\n+{}\n",
                "new ".repeat(550)
            ));
            if i + 1 == MAX_REVIEW_GROUPS {
                let plan = coordinator.prepare(&patch).unwrap();
                assert_eq!(plan.prepared().groups().len(), MAX_REVIEW_GROUPS);
                assert!(executor.register(plan).is_ok());
            }
        }
        let plan = coordinator.prepare(&patch).unwrap();
        assert_eq!(executor.register(plan), Err(RegisterError::TooManyGroups));
        assert!(started.try_recv().is_err());
    }

    #[tokio::test]
    async fn identical_text_from_another_plan_has_no_grant() {
        let (coordinator, patch, mut started) = fixture();
        let approved = coordinator.prepare(&patch).unwrap();
        let other = coordinator.prepare(&patch).unwrap();
        let agent = SupervisedReviews::approved(&approved);
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            other.run_supervised(&CancellationToken::new(), &agent, |_| {}),
        )
        .await
        .unwrap();
        assert!(matches!(
            result,
            Err(ReviewError::Provider(ProviderError::ContentRejected))
        ));
        assert!(started.try_recv().is_err());
    }

    #[tokio::test]
    async fn timeout_stops_the_child_and_does_not_cancel_its_parent() {
        let (coordinator, patch, mut started) = fixture();
        let plan = coordinator.prepare(&patch).unwrap();
        let mut agent = SupervisedReviews::approved(&plan);
        agent.call_limit = Duration::ZERO;
        let parent = CancellationToken::new();
        let result = plan.run_supervised(&parent, &agent, |_| {}).await;
        assert!(matches!(
            result,
            Err(ReviewError::Provider(ProviderError::ProviderTimeout))
        ));
        assert!(started.try_recv().unwrap().is_cancelled());
        assert!(started.try_recv().is_err());
        assert!(!parent.is_cancelled());
    }

    #[tokio::test]
    async fn cancellation_drops_in_flight_call_and_never_starts_second_group() {
        let (coordinator, patch, mut started) = fixture();
        let plan = coordinator.prepare(&patch).unwrap();
        assert_eq!(plan.prepared().groups().len(), 2);
        let agent = SupervisedReviews::approved(&plan);
        let parent = CancellationToken::new();
        let run = plan.run_supervised(&parent, &agent, |_| {});
        let cancel = async {
            let child = started.recv().await.unwrap();
            assert!(!child.is_cancelled());
            parent.cancel();
            child
        };
        let (outcome, child) =
            tokio::time::timeout(Duration::from_secs(2), async { tokio::join!(run, cancel) })
                .await
                .unwrap();
        assert!(matches!(
            outcome,
            Err(ReviewError::Provider(ProviderError::Cancelled))
        ));
        assert!(child.is_cancelled());
        assert!(started.try_recv().is_err());
    }
}
