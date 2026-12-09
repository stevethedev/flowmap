'use strict'
// CommonJS, a module object's methods, and an object made from Node's ServerResponse,
// whose setHeader and end deliver to the Client (Rules 1.13, 6.8).
var http = require('node:http')
var tag = require('./util').tag

var reply = Object.create(http.ServerResponse.prototype)
module.exports = reply

reply.set =
reply.header = function header(field, value) {
  this.setHeader(field, value)
  return this
}

reply.text = function text(body) {
  var out = tag(body)
  this.header('Content-Type', 'text/plain')
  this.size = out.length
  this.end(out)
  return this
}
