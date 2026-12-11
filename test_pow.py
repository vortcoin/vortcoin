#!/usr/bin/env python3
import hashlib, requests, json

RPC = "http://localhost:8545/rpc"
WALLET = "vort_q_1ccba45a9388c73ad585ad43cac47b4d2234350f"

# 1. Get challenge
ch = requests.post(RPC, json={"jsonrpc":"2.0","method":"get_mining_challenge","id":1}).json()
challenge = ch["result"]["challenge"]
difficulty = ch["result"]["difficulty"]
print(f"Challenge : {challenge}")
print(f"Difficulty: {difficulty}")

# 2. Solve PoW
nonce = 0
while True:
    h = hashlib.sha256((challenge + str(nonce)).encode()).digest()
    zeros = 0
    for b in h:
        if b == 0:
            zeros += 8
        else:
            zeros += 8 - b.bit_length()
            break
    if zeros >= difficulty:
        print(f"Solved    : nonce={nonce} (zeros={zeros})")
        break
    nonce += 1

# 3. Submit
r = requests.post(RPC, json={
    "jsonrpc":"2.0", "method":"submit_web_share",
    "params":{
        "worker_wallet": WALLET,
        "challenge": challenge,
        "nonce": nonce
    }, "id":1
}).json()

print(f"\nResult:")
print(json.dumps(r, indent=2))