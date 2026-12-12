package main

import (
	"errors"
	"net/netip"
	"regexp"
)

// 로컬 데모의 노드별 가상 설정입니다. 호스트의 네트워크와 디스크에 접근하지 않습니다.
type nodeConfig struct {
	Bridge      string `json:"bridge"`
	Address     string `json:"address"`
	Gateway     string `json:"gateway"`
	Firewall    bool   `json:"firewall"`
	InputPolicy string `json:"inputPolicy"`
	Storage     string `json:"storage"`
	CapacityGiB int    `json:"capacityGiB"`
	UsedGiB     int    `json:"usedGiB"`
}

func defaultNode(address string, used int) nodeConfig {
	return nodeConfig{Bridge: "vmbr0", Address: address, Gateway: "192.168.10.1", Firewall: true, InputPolicy: "DROP", Storage: "local-lvm", CapacityGiB: 512, UsedGiB: used}
}

var bridgeName = regexp.MustCompile(`^vmbr[0-9]{1,4}$`)

func usableIP(prefix netip.Prefix, ip netip.Addr) bool {
	if !ip.Is4() || !ip.IsGlobalUnicast() || !prefix.Contains(ip) || ip == prefix.Masked().Addr() {
		return false
	}
	return prefix.Contains(ip.Next())
}

func (c *cluster) configureNode(cmd command) error {
	current, ok := c.Infrastructure[cmd.Node]
	if !ok || cmd.Settings == nil {
		return errors.New("노드와 설정을 확인하세요.")
	}
	next := *cmd.Settings
	if !bridgeName.MatchString(next.Bridge) {
		return errors.New("브리지 이름은 vmbr 뒤에 숫자 1–4자리를 붙여야 합니다.")
	}
	ip, err := netip.ParsePrefix(next.Address)
	if err != nil || ip.Bits() < 1 || ip.Bits() > 30 || !usableIP(ip, ip.Addr()) {
		return errors.New("올바른 IPv4 주소와 접두사 길이를 입력하세요. 예시 192.168.10.11/24")
	}
	gateway, err := netip.ParseAddr(next.Gateway)
	if err != nil || !usableIP(ip, gateway) || ip.Addr() == gateway {
		return errors.New("같은 서브넷에서 노드와 다른 게이트웨이 주소를 입력하세요.")
	}
	for name, item := range c.Infrastructure {
		if name == cmd.Node {
			continue
		}
		other, _ := netip.ParsePrefix(item.Address)
		if ip.Addr() == other.Addr() || ip.Addr().String() == item.Gateway || gateway == other.Addr() {
			return errors.New("다른 노드의 주소와 게이트웨이를 확인하세요.")
		}
	}
	if next.InputPolicy != "ACCEPT" && next.InputPolicy != "DROP" && next.InputPolicy != "REJECT" {
		return errors.New("방화벽 입력 정책을 선택하세요.")
	}
	if !guestName.MatchString(next.Storage) {
		return errors.New("스토리지 이름은 영문 소문자, 숫자와 중간의 하이픈으로 1–63자까지 입력하세요.")
	}
	next.UsedGiB = current.UsedGiB
	if next.CapacityGiB < next.UsedGiB || next.CapacityGiB > 65536 {
		return errors.New("용량은 현재 사용량 이상, 최대 65,536 GiB까지 지정하세요.")
	}
	c.Infrastructure[cmd.Node] = next
	return nil
}
