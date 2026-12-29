import socket
import time

def scan_ports(ip, start_port, end_port):
    print(f"[*] Scanning {ip} from {start_port} to {end_port}...")
    open_ports = []
    for port in range(start_port, end_port + 1):
        s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        s.settimeout(0.1)
        if s.connect_ex((ip, port)) == 0:
            print(f"[+] TCP Port {port} is OPEN")
            open_ports.append(("TCP", port))
        s.close()
    return open_ports

if __name__ == "__main__":
    target = '192.168.0.250'
    # Focused scan on likely xpopup ports
    res = scan_ports(target, 2040, 2050)
    res += scan_ports(target, 2420, 2430)
    res += scan_ports(target, 12040, 12050)
    
    print(f"\n[*] Scan complete. Found {len(res)} open ports.")
