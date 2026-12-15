// A native window has one private pipe. The host owns all service connections for its lifetime.
import type { Service } from "../main/service";
import type { AgentProcess } from "../main/agent";
import { BENCH_ORDER, LABEL, measure, rig, type Fixture } from "../renderer/bench";
import type { StateFrame } from "../renderer/store";
import { discover } from "../main/discover";
import { localGpu } from "../main/local";
import { PUSH, type Invocations, type Reply } from "../shared/channels";

type Services = Pick<Service,"machines"|"currentMachine"|"selectMachine"|"removeMachine"|"peek"|"pairLocal"|"pairLan"|"pairSsh"|"request"|"endpoint"|"subscribe">;
type Agent = Pick<AgentProcess,"request"|"subscribe">;
type Channel = Exclude<keyof Invocations, `image:${string}` | `window:${string}` | "preview:put">;
type Calls = { [C in Channel]: (...args: Invocations[C][0]) => unknown } & {
  "benchmark:plan": (frame: StateFrame) => unknown;
  "benchmark:step": (fixture: Fixture, model: string, id: number) => unknown;
};
type Push = typeof PUSH[keyof typeof PUSH];
export type Packet = { id: number; reply: Reply<unknown> } | { event: Push; data: unknown };

export class Session {
  private readonly calls: Calls;
  private readonly inflight = new Map<number, AbortController>();
  private offAgent?: () => void;
  private offManager?: () => void;
  private closed = false;
  private generation = 0;

  constructor(service: Services, agent: Agent, private readonly write: (packet: Packet) => void) {
    const push = (event: Push, data: unknown) => { if (!this.closed) write({event, data}); };
    const change = (fn: () => void) => {
      this.generation++;
      this.offManager?.();
      this.offManager = undefined;
      this.cancel();
      fn();
    };
    this.calls = {
      "machines:list": () => service.machines(),
      "machines:current": () => service.currentMachine(),
      "machines:select": id => change(() => service.selectMachine(id)),
      "machines:remove": id => change(() => service.removeMachine(id)),
      "machines:peek": id => service.peek(id),
      "machines:discover": () => discover(),
      "pair:gpu": () => localGpu(),
      "pair:local": () => service.pairLocal(),
      "pair:lan": (host,port,code) => service.pairLan(host,port,code),
      "pair:ssh": (target,args,progressId) => service.pairSsh(target,args,p => push(PUSH.progress,{progressId,...p})),
      "benchmark:plan": frame => ({...rig(frame), steps: BENCH_ORDER.map(id => ({id, label: LABEL[id]}))}),
      "benchmark:step": (fixture, model, id) => {
        if (!BENCH_ORDER.includes(fixture) || !model || !Number.isSafeInteger(id)) throw new Error("Invalid benchmark request.");
        return measure(fixture, model, async body =>
          await this.calls["manager:request"]("POST", "/v1/chat/completions", body, id) as StateFrame);
      },
      "manager:request": async (method,path,body,id) => {
        if (id === undefined) return service.request(method,path,body);
        if (this.inflight.has(id)) throw new Error("Duplicate request number.");
        const controller = new AbortController();
        this.inflight.set(id,controller);
        try { return await service.request(method,path,body,controller.signal); }
        finally { this.inflight.delete(id); }
      },
      "manager:abort": id => this.inflight.get(id)?.abort(),
      "stream:subscribe": () => {
        const generation = this.generation;
        this.offManager ??= service.subscribe(
          m => { if (generation === this.generation) push(PUSH.streamMessage,m); },
          s => { if (generation === this.generation) push(PUSH.streamStatus,s); },
        );
      },
      "agent:request": async (method,path,body,withMachine) => {
        const generation = this.generation;
        if (withMachine) body = {...body as object,endpoint: await service.endpoint()};
        if (this.closed || generation !== this.generation) throw new Error("The selected machine changed.");
        return agent.request(method,path,body);
      },
      "agent:subscribe": () => { this.offAgent ??= agent.subscribe(e => push(PUSH.agentEvent,e)); },
    };
  }

  async receive(line: string): Promise<void> {
    if (this.closed) return;
    let id = 0;
    let reply: Reply<unknown>;
    try {
      const msg = JSON.parse(line);
      if (!Number.isSafeInteger(msg?.id) || msg.id <= 0) throw new Error("Invalid request number.");
      id = msg.id;
      if (!Object.hasOwn(this.calls,msg.channel) || !Array.isArray(msg.args)) throw new Error("Invalid native request.");
      const call = this.calls[msg.channel as keyof Calls] as (...args: unknown[]) => unknown;
      reply = {ok:true, value: (await call(...msg.args)) ?? null};
    } catch (err) { reply = {ok:false,error:(err as Error).message}; }
    if (!this.closed) this.write({id,reply});
  }

  private cancel(): void {
    for (const controller of this.inflight.values()) controller.abort();
  }

  close(): void {
    if (this.closed) return;
    this.closed = true;
    this.offManager?.();
    this.offAgent?.();
    this.cancel();
  }
}
