use super::EngineEvent;

pub trait LineParser {
    fn parse_line(&mut self, line: &str) -> Vec<EngineEvent>;

    fn settle(&mut self) -> Vec<EngineEvent> {
        Vec::new()
    }

    /// The model a reading resumed in the middle of a file starts from, for a format that names it apart from the usage.
    fn resume_model(&mut self, _model: &str) {}

    fn model(&self) -> &str {
        ""
    }
}

impl<P: LineParser + ?Sized> LineParser for Box<P> {
    fn parse_line(&mut self, line: &str) -> Vec<EngineEvent> {
        (**self).parse_line(line)
    }

    fn settle(&mut self) -> Vec<EngineEvent> {
        (**self).settle()
    }

    fn resume_model(&mut self, model: &str) {
        (**self).resume_model(model)
    }

    fn model(&self) -> &str {
        (**self).model()
    }
}
