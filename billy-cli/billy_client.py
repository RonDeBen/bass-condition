#!/usr/bin/env python3
"""
Billy Bass Client - Intelligence Layer

This is the "smart" part that talks to Billy Bass.
Billy Bass is just a dumb display/music visualizer.

Usage examples:
    # Check memory
    python billy_client.py --host 192.168.1.100 memory

    # Test different payload sizes
    python billy_client.py --host 192.168.1.100 test-payload --size 1024

    # Send a simple animation (JSON format)
    python billy_client.py --host 192.168.1.100 animate --pattern talk --duration 3

    # Send animation (compact binary format)
    python billy_client.py --host 192.168.1.100 animate --pattern talk --duration 3 --compact

    # Compare formats
    python billy_client.py compare-formats
"""

import argparse
import json
import random
import struct
import sys
from typing import List, Dict, Any
import requests


class MouthMovement:
    """Represents a single mouth movement"""
    def __init__(self, start_time_ms: int, is_opening: bool, speed: int, duration_ms: int):
        self.start_time_ms = start_time_ms
        self.is_opening = is_opening
        self.speed = speed
        self.duration_ms = duration_ms

    def to_json(self) -> Dict[str, Any]:
        return {
            "start_time_ms": self.start_time_ms,
            "is_opening": self.is_opening,
            "speed": self.speed,
            "duration_ms": self.duration_ms
        }


class CompactMovementChunk:
    """Compact binary format - 106 bytes for 10 movements"""
    BYTE_LEN = 6 + 10 * 10

    def __init__(self, chunk_id: int, total_chunks: int, movements: List[MouthMovement]):
        self.chunk_id = chunk_id
        self.total_chunks = total_chunks
        self.movements = movements[:10]  # Max 10 movements
        self.valid_count = len(self.movements)

    def to_bytes(self) -> bytes:
        """Serialize to 106 bytes"""
        data = bytearray()
        
        # Header (6 bytes)
        data.extend(struct.pack('<H', self.chunk_id))  # 2 bytes
        data.extend(struct.pack('<H', self.total_chunks))  # 2 bytes
        data.append(self.valid_count)  # 1 byte
        data.append(0)  # padding
        
        # Movements (10 * 10 bytes = 100 bytes, even if not all are valid)
        for i in range(10):
            if i < len(self.movements):
                m = self.movements[i]
                data.extend(struct.pack('<I', m.start_time_ms))  # 4 bytes
                data.extend(struct.pack('<H', min(m.duration_ms, 65535)))  # 2 bytes
                data.append(m.speed)  # 1 byte
                data.append(1 if m.is_opening else 0)  # 1 byte
                data.extend([0, 0])  # 2 bytes padding
            else:
                # Padding for unused slots
                data.extend([0] * 10)
        
        assert len(data) == self.BYTE_LEN, f"Expected {self.BYTE_LEN} bytes, got {len(data)}"
        return bytes(data)


class BillyBassClient:
    """Client for communicating with Billy Bass"""
    
    def __init__(self, host: str, port: int = 8080):
        self.base_url = f"http://{host}:{port}"
    
    def get_memory_status(self) -> Dict[str, Any]:
        """Get current memory status from Billy Bass"""
        response = requests.get(f"{self.base_url}/memory")
        response.raise_for_status()
        return response.json()
    
    def test_payload(self, size: int) -> Dict[str, Any]:
        """Test sending a payload of a specific size"""
        payload = b'X' * size
        response = requests.post(f"{self.base_url}/test-payload", data=payload)
        response.raise_for_status()
        return response.json()
    
    def send_command_json(self, movements: List[MouthMovement]) -> None:
        """Send command in JSON format (current implementation)"""
        command = {
            "audio": "",  # No audio for now
            "audio_format": "none",
            "mouth_movements": [m.to_json() for m in movements]
        }
        
        json_str = json.dumps(command)
        print(f"📤 Sending JSON command: {len(json_str)} bytes")
        
        response = requests.post(
            f"{self.base_url}/command",
            json=command,
            headers={"Content-Type": "application/json"}
        )
        response.raise_for_status()
        print(f"✅ Command sent successfully")
    
    def send_command_compact(self, movements: List[MouthMovement]) -> None:
        """Send command in compact binary format"""
        # Split into chunks of 10
        chunks = []
        for i in range(0, len(movements), 10):
            chunk_movements = movements[i:i+10]
            chunk = CompactMovementChunk(
                chunk_id=len(chunks),
                total_chunks=(len(movements) + 9) // 10,
                movements=chunk_movements
            )
            chunks.append(chunk)
        
        print(f"📤 Sending {len(chunks)} compact chunks ({len(chunks) * CompactMovementChunk.BYTE_LEN} bytes total)")
        
        for chunk in chunks:
            data = chunk.to_bytes()
            response = requests.post(
                f"{self.base_url}/command-compact",
                data=data,
                headers={"Content-Type": "application/octet-stream"}
            )
            response.raise_for_status()
            print(f"  ✅ Chunk {chunk.chunk_id + 1}/{chunk.total_chunks} sent ({len(data)} bytes)")


def generate_pattern(pattern_name: str, duration_seconds: float) -> List[MouthMovement]:
    """Generate movement patterns for testing"""
    movements = []
    current_time = 0
    
    if pattern_name == "talk":
        # Simulate talking - random syllables
        while current_time < duration_seconds * 1000:
            # Random syllable
            open_duration = random.randint(50, 200)
            close_duration = random.randint(50, 150)
            pause = random.randint(0, 100)
            speed = random.randint(150, 255)
            
            movements.append(MouthMovement(current_time, True, speed, open_duration))
            current_time += open_duration
            
            movements.append(MouthMovement(current_time, False, speed, close_duration))
            current_time += close_duration + pause
    
    elif pattern_name == "sing":
        # Sustained opening/closing - like singing
        while current_time < duration_seconds * 1000:
            duration = random.randint(200, 500)
            speed = random.randint(120, 200)
            is_opening = (len(movements) % 2) == 0
            
            movements.append(MouthMovement(current_time, is_opening, speed, duration))
            current_time += duration
    
    elif pattern_name == "test":
        # Simple test pattern - 5 open/close cycles
        for i in range(5):
            movements.append(MouthMovement(i * 600, True, 200, 250))
            movements.append(MouthMovement(i * 600 + 300, False, 200, 250))
    
    return movements


def compare_formats():
    """Compare JSON vs Compact binary format sizes"""
    print("\n" + "="*60)
    print("📊 FORMAT COMPARISON: JSON vs Compact Binary")
    print("="*60)
    
    test_cases = [
        (10, "Short animation (1 second)"),
        (50, "Medium animation (5 seconds)"),
        (100, "Long animation (10 seconds)"),
        (300, "Very long animation (30 seconds)"),
    ]
    
    for movement_count, description in test_cases:
        # Generate sample movements
        movements = [
            MouthMovement(i * 100, i % 2 == 0, 200, 100)
            for i in range(movement_count)
        ]
        
        # JSON size
        command = {
            "audio": "",
            "audio_format": "none",
            "mouth_movements": [m.to_json() for m in movements]
        }
        json_size = len(json.dumps(command))
        
        # Compact size
        chunk_count = (movement_count + 9) // 10
        compact_size = chunk_count * CompactMovementChunk.BYTE_LEN
        
        savings = ((json_size - compact_size) / json_size) * 100
        
        print(f"\n{description} ({movement_count} movements):")
        print(f"  JSON format:    {json_size:>6} bytes")
        print(f"  Compact format: {compact_size:>6} bytes")
        print(f"  Space saved:    {savings:>5.1f}%")
    
    print("\n" + "="*60 + "\n")


def main():
    parser = argparse.ArgumentParser(description="Billy Bass Client - Control your Billy Bass")
    parser.add_argument("--host", default="192.168.1.100", help="Billy Bass IP address")
    parser.add_argument("--port", type=int, default=8080, help="Billy Bass port")
    
    subparsers = parser.add_subparsers(dest="command", help="Command to execute")
    
    # Memory status
    subparsers.add_parser("memory", help="Get memory status")
    
    # Test payload
    payload_parser = subparsers.add_parser("test-payload", help="Test payload size")
    payload_parser.add_argument("--size", type=int, default=1024, help="Payload size in bytes")
    
    # Animate
    animate_parser = subparsers.add_parser("animate", help="Send animation")
    animate_parser.add_argument("--pattern", choices=["talk", "sing", "test"], 
                               default="test", help="Animation pattern")
    animate_parser.add_argument("--duration", type=float, default=3.0, 
                               help="Duration in seconds")
    animate_parser.add_argument("--compact", action="store_true", 
                               help="Use compact binary format")
    
    # Compare formats
    subparsers.add_parser("compare-formats", help="Compare JSON vs Compact format sizes")
    
    args = parser.parse_args()
    
    if not args.command:
        parser.print_help()
        return
    
    if args.command == "compare-formats":
        compare_formats()
        return
    
    client = BillyBassClient(args.host, args.port)
    
    try:
        if args.command == "memory":
            print("🔍 Checking memory status...")
            mem = client.get_memory_status()
            print(f"\n{'='*50}")
            print(f"Memory Status:")
            print(f"  Free:          {mem['free_bytes']:>8} bytes ({mem['free_bytes']/1024:.1f} KB)")
            print(f"  Largest Block: {mem['largest_block']:>8} bytes ({mem['largest_block']/1024:.1f} KB)")
            print(f"  Used:          {mem['used_percentage']:>7.1f}%")
            print(f"{'='*50}\n")
        
        elif args.command == "test-payload":
            print(f"🧪 Testing payload of {args.size} bytes...")
            result = client.test_payload(args.size)
            print(f"\n{'='*50}")
            print(f"Payload Test Results:")
            print(f"  Bytes sent:    {result['bytes_received']:>8} bytes")
            print(f"  Mem before:    {result['mem_before']:>8} bytes")
            print(f"  Mem after:     {result['mem_after']:>8} bytes")
            print(f"  Mem used:      {result['mem_used']:>8} bytes")
            print(f"{'='*50}\n")
        
        elif args.command == "animate":
            print(f"🎭 Generating '{args.pattern}' pattern for {args.duration}s...")
            movements = generate_pattern(args.pattern, args.duration)
            print(f"Generated {len(movements)} movements")
            
            if args.compact:
                client.send_command_compact(movements)
            else:
                client.send_command_json(movements)
    
    except requests.exceptions.RequestException as e:
        print(f"❌ Error: {e}", file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()

