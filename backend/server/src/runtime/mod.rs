pub mod clock;
pub mod embedding;
pub mod entropy;
pub mod inference;
pub mod outbound;
pub mod scheduler;
pub mod session;

impl crate::application::runtime_setup::RuntimePublication
    for ctxfab_inference::supervisor::Runtime
{
    fn is_available(&self) -> bool {
        Self::is_available(self)
    }

    fn publish(&self, binary: std::path::PathBuf) -> Result<(), std::path::PathBuf> {
        Self::publish(self, binary)
    }
}
