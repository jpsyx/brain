use super::*;

#[test]
fn ordinary_receiver_ownership_names_each_channel_and_frontend_without_placeholder_claims() {
    for kind in AgentKind::ALL {
        for (channel, role, title) in [
            (
                Channel::Email,
                crate::ownership::model::SessionRole::Email,
                "Email",
            ),
            (
                Channel::Sms,
                crate::ownership::model::SessionRole::Sms,
                "SMS",
            ),
        ] {
            let temporary = tempfile::tempdir_in("/tmp").unwrap();
            let (mut app, _mine) = test_app_with_ownership(&temporary, kind);
            app.receiver.record_intent(true);
            let db = Db::open(app.context.workspace()).unwrap();
            match channel {
                Channel::Email => {
                    accept_email_job(&app, &db, "record this run", 100);
                }
                Channel::Sms => {
                    super::receiver_durable_support::accept_sms_job(
                        &app,
                        &db,
                        "record this run",
                        100,
                    );
                }
            }
            app.brain
                .replace_receiver_transport(TransportRecording::default().transport());
            app.tick_receiver();
            let rows = owned_launches(&temporary);
            assert_eq!(rows.len(), 1, "{kind:?} {channel:?}");
            assert_eq!(
                (rows[0].role, rows[0].tab_title.as_str(), rows[0].frontend),
                (role, title, kind)
            );
            assert!(rows[0].native_id.is_none());
        }
    }
}
