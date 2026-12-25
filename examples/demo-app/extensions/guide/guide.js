// The demo's shell extension: its one entry module. backroom mounts `guide-tour` on every screen of
// both panels, and `guide-inbox` on `main` for admins (`shell_element_for`). Nothing imports this
// file; the elements live in the files below, on backroom's extension kit.
import './tour.js'
import './inbox.js'
