// sendIt sends through this.props. run types the props as a reply (Rule 1.15) between two
// calls through the same methods: the second is not given the first's walk (Rule 5.1), since
// the props it read dispatch otherwise now, and its send reaches the Client (Rule 6.12).
import { Component } from "react";
import type { FastifyReply } from "fastify";
function learn(reply: FastifyReply): void { }
export class Panel extends Component<any> {
  w1(body: string): void { this.w2(body); }
  w2(body: string): void { this.w3(body); }
  w3(body: string): void { this.w4(body); }
  w4(body: string): void { this.sendIt(body); }
  sendIt(body: string): void { const p = this.props; p.send(body); }
  run(body: string): void {
    this.w1(body);
    learn(this.props);
    this.w1(body);
  }
}
