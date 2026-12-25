---
"flowmap": minor
---

Unknown calls now include calls through an interface in your own code that nothing implements, such as a package's seam to
HubSpot (`providers.hubspot.createDeal`). They are named by package and type (`@acme/crm` `Providers.hubspot.*`), so you can
teach them as an actor from Diagnostics like a call into an outside package.
