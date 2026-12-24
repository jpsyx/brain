#!/bin/sh
case " $* " in
  *" --version "*) printf '%s\n' '2.1.345 (Claude Code)' ;;
  *" --help "*) printf '%s\n' '--append-system-prompt --append-system-prompt-file --system-prompt-snapshot <on|off>' ;;
  *" auth status --json "*)
    printf '%s\n' '{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","subscriptionType":"max","email":"fixture@example.com","orgId":"org-fixture","orgName":"Fixture","accountId":"acct-fixture"}'
    ;;
  *) printf '%s\0' "$@" ;;
esac
