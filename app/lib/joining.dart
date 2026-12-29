import 'src/rust/api.dart';

/// What still has to happen before a new account can sign in, a sentence each.
/// As dashboard/src/joining.ts: change them together.
List<String> whatNext(Waits waits, String email) => [
  if (waits.confirm) 'We sent a link to $email. Open it within 24 hours to confirm the address.',
  if (waits.approval) ...[
    '${waits.confirm ? 'Then whoever' : 'Whoever'} runs this relay has to approve your account.',
    waits.confirm ? 'You\'ll get an email when they have.' : 'Sign in later to see whether they have.',
  ],
  'If you already had an account with this address, nothing changed: sign in instead.',
];
