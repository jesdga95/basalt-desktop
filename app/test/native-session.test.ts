import { expect, it, vi } from "vitest";
import { Session, type Packet } from "../src/native/session";
import type { Service } from "../src/main/service";
import type { AgentProcess } from "../src/main/agent";

function fixture() {
  const packets: Packet[] = [];
  const cancel = vi.fn();
  const service = {
    machines: () => [{ name: "machine" }],
    endpoint: async () => ({token:"private"}),
    subscribe: vi.fn(() => cancel), selectMachine: vi.fn(),
    request: vi.fn(async () => ({state:"stopped"})),
  };
  const agent = {request:vi.fn(async () => ({id:"chat"})),subscribe:vi.fn(() => cancel)};
  const session = new Session(service as unknown as Service,agent as unknown as AgentProcess,p => packets.push(p));
  let id = 0;
  const send = (channel:string,...args:unknown[]) => session.receive(JSON.stringify({id:++id,channel,args}));
  return {service,agent,session,packets,send,cancel};
}

it("delivers correlated results without putting the model endpoint on the pipe",async () => {
  const {agent,packets,send} = fixture();
  await send("machines:list");
  await send("agent:request","POST","/a/v1/chats/id/send",{text:"hello"},true);
  expect(agent.request).toHaveBeenCalledWith("POST","/a/v1/chats/id/send",{text:"hello",endpoint:{token:"private"}});
  expect(packets).toEqual([{id:1,reply:{ok:true,value:[{name:"machine"}]}},{id:2,reply:{ok:true,value:{id:"chat"}}}]);
});
it("rejects unknown channels, including object properties",async () => {
  const {send,packets} = fixture();
  await send("toString");
  expect(packets[0]).toMatchObject({id:1,reply:{ok:false}});
});
it("subscribes only once and detaches on selection and exit",async () => {
  const {session,service,send,cancel} = fixture();
  await send("stream:subscribe");await send("stream:subscribe");await send("agent:subscribe");
  expect(service.subscribe).toHaveBeenCalledTimes(1);
  await send("machines:select","other");
  expect(cancel).toHaveBeenCalledTimes(1);
  await send("stream:subscribe");
  session.close();session.close();
  expect(cancel).toHaveBeenCalledTimes(3);
});
it("cancels an in-flight Manager request when the UI aborts it",async () => {
  const {service,send} = fixture();
  const pending = send("manager:request","GET","/m/v1/server",null,7);
  await send("manager:abort",7);
  await pending;
  expect(service.request).toHaveBeenCalledWith("GET","/m/v1/server",null,expect.objectContaining({aborted:true}));
});

it("uses the shared benchmark payload and cancels only the requested measurement",async () => {
  const {service,send,packets}=fixture();
  await send("benchmark:plan",{models:[{id:"tiny",status:{value:"loaded"}}],live:{state:"idle"}});
  expect(packets[0]).toMatchObject({reply:{ok:true,value:{ready:true,model:"tiny",busy:false}}});
  service.request.mockResolvedValueOnce({state:"idle",timings:{predicted_n:42,predicted_per_second:7,prompt_per_second:90}} as {state:string});
  const step=send("benchmark:step","conv","tiny",-1);
  await send("manager:abort",-1);
  await step;
  expect(service.request).toHaveBeenCalledWith("POST","/v1/chat/completions",expect.objectContaining({model:"tiny",max_tokens:1200}),expect.objectContaining({aborted:true}));
  expect(packets).toContainEqual(expect.objectContaining({id:2,reply:{ok:true,value:expect.objectContaining({tps:7,n:42})}}));
  await send("benchmark:step","unknown","tiny",-2);
  expect(service.request).toHaveBeenCalledTimes(1);
});
