// The background-warning scan's fixture (crates/lil-testkit/tests/background_warnings.rs). It is
// never compiled. A line with a site ends with a comment naming how the scan must read it:
// `reported`, `answered`, `answered without an error return` or `bare`; a line that must hold no
// site ends with `not a site`.

fn reported() {
    tracing::warn!("a background failure"); // reported
    Diagnostics::report(code, place, message, data);
}

fn reported_through_the_tools_sink(dispatcher: &Dispatcher, ctx: &Ctx) {
    dispatcher.report_error(code, &ctx.tool, message);
    tracing::warn!(tool = %ctx.tool, "a report before the macro counts too"); // reported
}

fn a_report_in_a_nested_block_does_not_count(ctx: &Ctx) {
    tracing::warn!(tool = %ctx.tool, "the pick log couldn't take a line"); // bare
    if let Some(dispatcher) = &ctx.redispatch {
        dispatcher.report_error(code, &ctx.tool, message);
    }
    let _ = |e| {
        diagnostics.report(code, place, e, data);
    };
}

fn reported_on_a_diagnostics_receiver(&self) {
    tracing::error!("a failure"); // reported
    self.diagnostics.report(code, place, message, data);
}

fn reported_on_an_error_sink(sink: &dyn ErrorSink) {
    warn!("a failure"); // reported
    ErrorSink::report(sink, code, place, message, data);
}

fn reported_through_an_app_s_reporting_path(e: &io::Error) {
    tracing::warn!(error = %e, "the app state can't be read"); // reported
    diagnostics::report(&APP_STATE_UNUSABLE, &at, "The app's state can't be read.", data);
}

fn reported_through_the_app_s_path_in_full() {
    tracing::error!("a launch was lost"); // reported
    crate::diagnostics::report(&APP_LAUNCH_FAILED, &at, "A launch was lost.", data);
}

fn a_pass_is_no_report() {
    tracing::warn!("a failure"); // bare
    diagnostics::passed(&APP_STATE_UNUSABLE, &at);
}

fn another_path_s_report_does_not_count() {
    tracing::warn!("a failure"); // bare
    jobs::report(code, place);
}

fn a_report_outside_the_block_does_not_count(x: bool) {
    if x {
        tracing::warn!("a failure"); // bare
    }
    diagnostics.report(code, place, message, data);
}

fn a_report_on_another_receiver_does_not_count(&self) {
    tracing::warn!("a failure"); // bare
    self.jobs.report(&self.id, |r| r.all_cached = true);
}

fn answered(by: &Session) -> Result<(), ErrorBody> {
    tracing::warn!(answered = true, caller = %by.caller, "refused"); // answered
    return Err(refused(by));
}

fn answered_by_a_tail(e: &StateError) -> ErrorBody {
    tracing::error!(answered = true, error = %e, "state.db failed"); // answered
    let next = match e {
        StateError::Corrupt(_) => "run lil doctor",
        _ => "retry",
    };
    ErrorBody::new(&STATE_UNAVAILABLE, next, "")
}

fn answered_in_a_match_arm(r: Result<u8, E>) -> Result<u8, E> {
    match r {
        Ok(v) => Ok(v),
        Err(e) => {
            tracing::warn!( // answered
                answered = true,
                error = %e,
                "a failure"
            );
            Err(e)
        }
    }
}

fn answered_by_an_outcome(text: String) -> Outcome {
    tracing::error!(answered = true, panic = %text, "a tool panicked"); // answered
    Outcome::Error {
        error: core_bug(text),
    }
}

fn answered_with_no_return() {
    tracing::warn!(answered = true, "a failure"); // answered without an error return
    keep_going();
}

fn an_err_before_the_site_does_not_count(bad: bool) -> Result<(), E> {
    if bad {
        return Err(E);
    }
    tracing::warn!(answered = true, "a failure"); // answered without an error return
    Ok(())
}

fn an_err_in_a_nested_block_does_not_count(bad: bool) -> Result<(), E> {
    tracing::warn!(answered = true, "a failure"); // answered without an error return
    if bad {
        return Err(E);
    }
    Ok(())
}

fn err_patterns_do_not_count(r: Result<(), E>) {
    tracing::warn!(answered = true, "a failure"); // answered without an error return
    match r {
        Err(e) if e.is_busy() => retry(),
        Err(E::Gone(_)) => {}
        Ok(()) | Err(_) => {}
    }
    let Err(e) = r else { return };
}

fn an_err_inside_call_or_macro_arguments_does_not_count(r: Result<(), E>, tx: Sender) {
    tracing::warn!(answered = true, "a failure"); // answered without an error return
    tx.send(Err(e));
    let busy = matches!(r, Err(_));
    queue(move |obj| finish(obj, Err(x)));
    reply(ErrorBody::new(&STATE_UNAVAILABLE, "", ""));
    keep([Outcome::Error { error }]);
}

fn a_report_wins_over_the_field() {
    tracing::warn!(answered = true, "a failure"); // reported
    diagnostics.report(code, place, message, data);
}

fn spellings() {
    warn!("a bare warn"); // bare
    tracing::error! {"braces"}; // bare
    log::warn!["brackets"]; // bare
    tracing::event!(tracing::Level::WARN, "an event at warning level"); // bare
    tracing::event!(Level::ERROR, "an event at error level"); // bare
    tracing::event!(Level::INFO, "an event at info level"); // not a site
    tracing::warn!(answered_later = true, "a field that only begins so"); // bare
    tracing::info!("a warn!(…) in text"); // not a site
    let s = "tracing::warn!(\"in a string\")"; // not a site
    let r = r#"warn!("in a raw string") { "#; // not a site
    let c = ('{', b'}', '\''); /* warn!("in a comment") */ // not a site
    my_warn!("a macro whose name only ends so"); // not a site
    macro_rules! warn { () => {} } // not a site
}

fn braces_in_strings_and_chars_do_not_move_blocks(x: &str) {
    let _ = ("{", '{', r"{", b"{");
    tracing::warn!("x {} {{", x); // reported
    diagnostics.report(code, place, "}", data);
}

#[cfg(test)]
mod tests {
    fn in_a_test_module() {
        tracing::warn!("in a test module");
    }
}

#[cfg(test)]
mod more;
