// Local integration harness. The in-memory codec lives only as long as this test process.
import { createInterface } from "node:readline";
import { randomUUID } from "node:crypto";
import { Service } from "../../src/main/service";
import { AgentProcess } from "../../src/main/agent";
import { Session } from "../../src/native/session";
const userData = process.env.BASALT_E2E_USER_DATA;
if (!userData) throw new Error("Set the temporary test profile.");
const opts = { userData, resources: userData };
const keys = new Map<string,string>();
const service = new Service({...opts, codec:{
  async encrypt(value) { const id=randomUUID(); keys.set(id,value);return Buffer.from(id); },
  async decrypt(id) { const value=keys.get(id.toString());if(!value) throw new Error("Missing fixture");return value; },
}});
const agent = new AgentProcess(opts);
const session = new Session(service,agent,p => process.stdout.write(JSON.stringify(p)+"\n"));
createInterface({input:process.stdin}).on("line",l=>void session.receive(l)).on("close",()=>{
  session.close();agent.stop();service.shutdown();process.exit(0);
});
