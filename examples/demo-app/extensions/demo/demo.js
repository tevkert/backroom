// The demo extension's one entry module. backroom loads it as `demo.js?id=…`; nothing imports it,
// because `import './demo.js'` is another URL and would run it a second time. The elements live in
// the files below, on backroom's extension kit (`/vendor/backroom/kit/v1/kit.js`), and their words
// in `words.js`.
import './fields.js'
import './widgets.js'
import './workbench.js'
import './shipment.js'
import './tracking.js'
