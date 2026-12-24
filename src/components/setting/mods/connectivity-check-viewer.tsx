import { CheckRounded, CloseRounded } from '@mui/icons-material'
import {
  Box,
  Button,
  Checkbox,
  Chip,
  Divider,
  FormControlLabel,
  InputAdornment,
  List,
  ListItem,
  ListItemText,
  MenuItem,
  Stack,
  TextField,
  Typography,
} from '@mui/material'
import { useLockFn } from 'ahooks'
import dayjs from 'dayjs'
import { forwardRef, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'

import {
  BaseDialog,
  BaseStyledSelect,
  BaseStyledTextField,
  type DialogRef,
  Switch,
  TooltipIcon,
} from '@/components/base'
import { useVerge } from '@/hooks/use-verge'
import { useProxiesData } from '@/providers/app-data-context'
import {
  getConnectivityCandidates,
  getConnectivityStatus,
  runConnectivityCheckNow,
} from '@/services/cmds'
import { mutate } from '@/services/mutate'
import { showNotice } from '@/services/notice-service'
import { setCacheData, useQuery } from '@/services/query-client'
import { isChainNodeName, resolveMember } from '@/types/proxy-view'

import { useSettingDialog } from '../settings-search-context'

const DEFAULT_URL = 'https://www.google.com/generate_204'
const DEFAULT_INTERVAL_SECONDS = 60
const DEFAULT_LATENCY_THRESHOLD_MS = 800
const DEFAULT_TIMEOUT_MS = 5000

const ACTION_LABEL_KEYS: Record<string, string> = {
  ok: 'settings.modals.connectivity-check.options.actionOk',
  switched: 'settings.modals.connectivity-check.options.actionSwitched',
  main_list_switched:
    'settings.modals.connectivity-check.options.actionMainListSwitched',
  clash_disabled:
    'settings.modals.connectivity-check.options.actionClashDisabled',
  error: 'settings.modals.connectivity-check.options.actionError',
  ready: 'settings.modals.connectivity-check.options.actionReady',
  disabled: 'settings.modals.connectivity-check.options.actionDisabled',
}

const STAGE_LABEL_KEYS: Record<string, string> = {
  current: 'settings.modals.connectivity-check.options.stageCurrent',
  backup: 'settings.modals.connectivity-check.options.stageBackup',
  main: 'settings.modals.connectivity-check.options.stageMain',
}

interface ConnectivityFormValues {
  enable: boolean
  url: string
  intervalSeconds: number
  latencyThresholdMs: number
  timeoutMs: number
  mainGroup: string
  backupNodes: string[]
  useMainList: boolean
}

const buildInitialValues = (
  verge?: IVergeConfig | null,
): ConnectivityFormValues => ({
  enable: verge?.enableScheduledConnectivityCheck ?? false,
  url: verge?.connectivityCheckUrl ?? DEFAULT_URL,
  intervalSeconds:
    verge?.connectivityCheckIntervalSeconds ?? DEFAULT_INTERVAL_SECONDS,
  latencyThresholdMs:
    verge?.connectivityCheckLatencyThresholdMs ?? DEFAULT_LATENCY_THRESHOLD_MS,
  timeoutMs: verge?.connectivityCheckTimeoutMs ?? DEFAULT_TIMEOUT_MS,
  mainGroup: verge?.connectivityMainGroup ?? '',
  backupNodes: verge?.connectivityBackupNodes ?? [],
  useMainList: verge?.connectivityUseMainList ?? false,
})

const parsePositiveInt = (raw: string, fallback: number, min: number) => {
  const parsed = Number.parseInt(raw, 10)
  if (!Number.isFinite(parsed)) return fallback
  return Math.max(min, parsed)
}

export const ConnectivityCheckViewer = forwardRef<DialogRef>((_, ref) => {
  const { t } = useTranslation()
  const { verge, patchVerge } = useVerge()
  const [open, setOpen] = useState(false)
  const [values, setValues] = useState<ConnectivityFormValues>(() =>
    buildInitialValues(null),
  )
  const [nodeFilter, setNodeFilter] = useState('')

  useSettingDialog(ref, 'connectivity-check', open, () => ({
    open: () => {
      setValues(buildInitialValues(verge))
      setNodeFilter('')
      setOpen(true)
    },
    close: () => setOpen(false),
  }))

  const { proxyView } = useProxiesData(open)

  const statusQuery = useQuery({
    queryKey: ['getConnectivityCheckStatus'],
    queryFn: getConnectivityStatus,
    enabled: open,
    refetchInterval: open ? 5000 : false,
  })

  const candidatesQuery = useQuery({
    queryKey: ['getConnectivityCandidates'],
    queryFn: getConnectivityCandidates,
    enabled: open,
  })

  const fallbackCandidates = useMemo(() => {
    if (!proxyView) {
      return { groups: [] as string[], mainListNodes: [] as string[] }
    }
    const groups = proxyView.groups.map((group) => group.name)
    const mainListNodes = proxyView.groups
      .flatMap((group) => group.members)
      .filter(
        (member) => member.kind === 'node' && !isChainNodeName(member.name),
      )
      .map((member) => resolveMember(proxyView, member))
      .filter((member) => member.kind === 'node')
      .map((member) => member.node.name)
    return { groups, mainListNodes: [...new Set(mainListNodes)] }
  }, [proxyView])

  const groupOptions = useMemo(() => {
    const names = candidatesQuery.data?.groups?.length
      ? candidatesQuery.data.groups
      : fallbackCandidates.groups
    return [
      ...new Set([...names, ...(values.mainGroup ? [values.mainGroup] : [])]),
    ]
  }, [candidatesQuery.data, fallbackCandidates.groups, values.mainGroup])

  const nodeOptions = useMemo(() => {
    const names = candidatesQuery.data?.mainListNodes?.length
      ? candidatesQuery.data.mainListNodes
      : fallbackCandidates.mainListNodes
    return [...new Set([...values.backupNodes, ...names])]
  }, [
    candidatesQuery.data,
    fallbackCandidates.mainListNodes,
    values.backupNodes,
  ])

  const filteredNodes = useMemo(() => {
    const keyword = nodeFilter.trim().toLocaleLowerCase()
    if (!keyword) return nodeOptions
    return nodeOptions.filter((name) =>
      name.toLocaleLowerCase().includes(keyword),
    )
  }, [nodeFilter, nodeOptions])

  const status = statusQuery.data
  const probed = status?.lastProbed ?? []
  const logs = status?.lastLogs ?? []

  const onSave = useLockFn(async () => {
    try {
      await patchVerge({
        enableScheduledConnectivityCheck: values.enable,
        connectivityCheckUrl: values.url.trim() || DEFAULT_URL,
        connectivityCheckIntervalSeconds: values.intervalSeconds,
        connectivityCheckLatencyThresholdMs: values.latencyThresholdMs,
        connectivityCheckTimeoutMs: values.timeoutMs,
        connectivityMainGroup: values.mainGroup || null,
        connectivityBackupNodes: values.backupNodes,
        connectivityUseMainList: values.useMainList,
      })
      setOpen(false)
    } catch (err) {
      showNotice.error(err)
    }
  })

  const onRunNow = useLockFn(async () => {
    try {
      await mutate(runConnectivityCheckNow, {
        id: 'run-connectivity-check',
        onFulfilled: (result) => {
          void setCacheData(['getConnectivityCheckStatus'], result.status)
        },
        revalidate: [['getConnectivityCheckStatus']],
      })
    } catch {}
  })

  const toggleBackupNode = (name: string) => {
    setValues((current) => ({
      ...current,
      backupNodes: current.backupNodes.includes(name)
        ? current.backupNodes.filter((item) => item !== name)
        : [...current.backupNodes, name],
    }))
  }

  const selectFilteredNodes = () => {
    setValues((current) => ({
      ...current,
      backupNodes: [...new Set([...current.backupNodes, ...filteredNodes])],
    }))
  }

  const formatCheckedAt = (value: number | null | undefined) => {
    if (value == null) {
      return t('settings.modals.connectivity-check.messages.neverChecked')
    }
    const ms = value < 1e11 ? value * 1000 : value
    return dayjs(ms).format('YYYY-MM-DD HH:mm:ss')
  }

  const formatAction = (action: string | null | undefined) => {
    if (!action) return '—'
    const key = ACTION_LABEL_KEYS[action]
    return key ? t(key) : action
  }

  const formatStage = (stage: string) => {
    const key = STAGE_LABEL_KEYS[stage]
    return key ? t(key) : stage
  }

  return (
    <BaseDialog
      open={open}
      title={t('settings.modals.connectivity-check.title')}
      contentSx={{ width: 560 }}
      okBtn={t('shared.actions.save')}
      cancelBtn={t('shared.actions.cancel')}
      onClose={() => setOpen(false)}
      onCancel={() => setOpen(false)}
      onOk={onSave}
    >
      <span data-settings-dialog="connectivity-check" />
      <Typography variant="body2" color="text.secondary" sx={{ mb: 1 }}>
        {t('settings.modals.connectivity-check.description')}
      </Typography>

      <List dense>
        <ListItem
          data-setting-target="settings.modals.connectivity-check.fields.enable"
          sx={{ padding: '5px 2px' }}
        >
          <ListItemText
            primary={t('settings.modals.connectivity-check.fields.enable')}
            sx={{ maxWidth: 'fit-content' }}
          />
          <TooltipIcon
            title={t('settings.modals.connectivity-check.tooltips.enable')}
            sx={{ opacity: '0.7' }}
          />
          <Switch
            edge="end"
            checked={values.enable}
            onChange={(_, checked) =>
              setValues((current) => ({ ...current, enable: checked }))
            }
            sx={{ marginLeft: 'auto' }}
          />
        </ListItem>

        <ListItem
          data-setting-target="settings.modals.connectivity-check.fields.url"
          sx={{ padding: '5px 2px' }}
        >
          <ListItemText
            primary={t('settings.modals.connectivity-check.fields.url')}
            sx={{ maxWidth: 'fit-content' }}
          />
          <TooltipIcon
            title={t('settings.modals.connectivity-check.tooltips.url')}
            sx={{ opacity: '0.7' }}
          />
          <TextField
            size="small"
            value={values.url}
            placeholder={DEFAULT_URL}
            onChange={(event) =>
              setValues((current) => ({ ...current, url: event.target.value }))
            }
            sx={{ width: 260, marginLeft: 'auto' }}
          />
        </ListItem>

        <ListItem
          data-setting-target="settings.modals.connectivity-check.fields.intervalSeconds"
          sx={{ padding: '5px 2px' }}
        >
          <ListItemText
            primary={t(
              'settings.modals.connectivity-check.fields.intervalSeconds',
            )}
            sx={{ maxWidth: 'fit-content' }}
          />
          <TooltipIcon
            title={t(
              'settings.modals.connectivity-check.tooltips.intervalSeconds',
            )}
            sx={{ opacity: '0.7' }}
          />
          <TextField
            size="small"
            type="number"
            value={values.intervalSeconds}
            onChange={(event) =>
              setValues((current) => ({
                ...current,
                intervalSeconds: parsePositiveInt(
                  event.target.value,
                  DEFAULT_INTERVAL_SECONDS,
                  1,
                ),
              }))
            }
            sx={{ width: 150, marginLeft: 'auto' }}
            slotProps={{
              input: {
                endAdornment: (
                  <InputAdornment position="end">
                    {t('shared.units.seconds')}
                  </InputAdornment>
                ),
              },
              htmlInput: { min: 1 },
            }}
          />
        </ListItem>

        <ListItem
          data-setting-target="settings.modals.connectivity-check.fields.latencyThresholdMs"
          sx={{ padding: '5px 2px' }}
        >
          <ListItemText
            primary={t(
              'settings.modals.connectivity-check.fields.latencyThresholdMs',
            )}
            sx={{ maxWidth: 'fit-content' }}
          />
          <TooltipIcon
            title={t(
              'settings.modals.connectivity-check.tooltips.latencyThresholdMs',
            )}
            sx={{ opacity: '0.7' }}
          />
          <TextField
            size="small"
            type="number"
            value={values.latencyThresholdMs}
            onChange={(event) =>
              setValues((current) => ({
                ...current,
                latencyThresholdMs: parsePositiveInt(
                  event.target.value,
                  DEFAULT_LATENCY_THRESHOLD_MS,
                  1,
                ),
              }))
            }
            sx={{ width: 150, marginLeft: 'auto' }}
            slotProps={{
              input: {
                endAdornment: (
                  <InputAdornment position="end">
                    {t('shared.units.milliseconds')}
                  </InputAdornment>
                ),
              },
              htmlInput: { min: 1 },
            }}
          />
        </ListItem>

        <ListItem
          data-setting-target="settings.modals.connectivity-check.fields.timeoutMs"
          sx={{ padding: '5px 2px' }}
        >
          <ListItemText
            primary={t('settings.modals.connectivity-check.fields.timeoutMs')}
            sx={{ maxWidth: 'fit-content' }}
          />
          <TooltipIcon
            title={t('settings.modals.connectivity-check.tooltips.timeoutMs')}
            sx={{ opacity: '0.7' }}
          />
          <TextField
            size="small"
            type="number"
            value={values.timeoutMs}
            onChange={(event) =>
              setValues((current) => ({
                ...current,
                timeoutMs: parsePositiveInt(
                  event.target.value,
                  DEFAULT_TIMEOUT_MS,
                  1,
                ),
              }))
            }
            sx={{ width: 150, marginLeft: 'auto' }}
            slotProps={{
              input: {
                endAdornment: (
                  <InputAdornment position="end">
                    {t('shared.units.milliseconds')}
                  </InputAdornment>
                ),
              },
              htmlInput: { min: 1 },
            }}
          />
        </ListItem>

        <ListItem
          data-setting-target="settings.modals.connectivity-check.fields.mainGroup"
          sx={{ padding: '5px 2px' }}
        >
          <ListItemText
            primary={t('settings.modals.connectivity-check.fields.mainGroup')}
            sx={{ maxWidth: 'fit-content' }}
          />
          <TooltipIcon
            title={t('settings.modals.connectivity-check.tooltips.mainGroup')}
            sx={{ opacity: '0.7' }}
          />
          <BaseStyledSelect
            value={values.mainGroup}
            onChange={(event) =>
              setValues((current) => ({
                ...current,
                mainGroup: event.target.value as string,
              }))
            }
            sx={{ width: 180, marginLeft: 'auto', mr: 0 }}
          >
            <MenuItem value="">
              {t('settings.modals.connectivity-check.options.autoGroup')}
            </MenuItem>
            {groupOptions.map((name) => (
              <MenuItem key={name} value={name}>
                {name}
              </MenuItem>
            ))}
          </BaseStyledSelect>
        </ListItem>

        <ListItem
          data-setting-target="settings.modals.connectivity-check.fields.backupNodes"
          sx={{ display: 'block', padding: '5px 2px' }}
        >
          <Stack direction="row" spacing={1} sx={{ alignItems: 'center' }}>
            <ListItemText
              primary={t(
                'settings.modals.connectivity-check.fields.backupNodes',
              )}
              sx={{ maxWidth: 'fit-content' }}
            />
            <TooltipIcon
              title={t(
                'settings.modals.connectivity-check.tooltips.backupNodes',
              )}
              sx={{ opacity: '0.7' }}
            />
          </Stack>
          <Typography variant="caption" color="warning.main">
            {t('settings.modals.connectivity-check.messages.backupWarning')}
          </Typography>
          <Box sx={{ display: 'flex', alignItems: 'center', gap: 1, mt: 1 }}>
            <BaseStyledTextField
              value={nodeFilter}
              placeholder={t(
                'settings.modals.connectivity-check.fields.nodeFilter',
              )}
              onChange={(event) => setNodeFilter(event.target.value)}
            />
            <Button
              size="small"
              disabled={filteredNodes.length === 0}
              onClick={selectFilteredNodes}
              sx={{ flexShrink: 0, whiteSpace: 'nowrap' }}
            >
              {t('settings.modals.connectivity-check.actions.selectFiltered')}
            </Button>
            {values.backupNodes.length > 0 && (
              <Button
                size="small"
                onClick={() =>
                  setValues((current) => ({ ...current, backupNodes: [] }))
                }
                sx={{ flexShrink: 0, whiteSpace: 'nowrap' }}
              >
                {t(
                  'settings.modals.connectivity-check.actions.clearBackupNodes',
                )}
              </Button>
            )}
          </Box>
          <Box
            sx={{
              mt: 1,
              maxHeight: 150,
              overflowY: 'auto',
              border: 1,
              borderColor: 'divider',
              borderRadius: 1,
            }}
          >
            {filteredNodes.length === 0 ? (
              <Typography variant="body2" color="text.secondary" sx={{ p: 1 }}>
                {t('settings.modals.connectivity-check.messages.noCandidates')}
              </Typography>
            ) : (
              filteredNodes.map((name) => (
                <FormControlLabel
                  key={name}
                  sx={{ display: 'flex', mx: 0, px: 1 }}
                  control={
                    <Checkbox
                      size="small"
                      checked={values.backupNodes.includes(name)}
                      onChange={() => toggleBackupNode(name)}
                    />
                  }
                  label={name}
                />
              ))
            )}
          </Box>
          {values.backupNodes.length > 0 && (
            <Stack
              direction="row"
              spacing={0.5}
              sx={{ flexWrap: 'wrap', mt: 1 }}
            >
              {values.backupNodes.map((name) => (
                <Chip
                  key={name}
                  size="small"
                  label={name}
                  onDelete={() => toggleBackupNode(name)}
                />
              ))}
            </Stack>
          )}
        </ListItem>

        <ListItem
          data-setting-target="settings.modals.connectivity-check.fields.useMainList"
          sx={{ padding: '5px 2px' }}
        >
          <ListItemText
            primary={t('settings.modals.connectivity-check.fields.useMainList')}
            sx={{ maxWidth: 'fit-content' }}
          />
          <TooltipIcon
            title={t('settings.modals.connectivity-check.tooltips.useMainList')}
            sx={{ opacity: '0.7' }}
          />
          <Switch
            edge="end"
            checked={values.useMainList}
            onChange={(_, checked) =>
              setValues((current) => ({ ...current, useMainList: checked }))
            }
            sx={{ marginLeft: 'auto' }}
          />
        </ListItem>
      </List>

      <Divider sx={{ my: 1 }} />

      <Box data-setting-target="settings.modals.connectivity-check.fields.status">
        <Stack direction="row" spacing={1} sx={{ alignItems: 'center', mb: 1 }}>
          <Typography variant="subtitle2">
            {t('settings.modals.connectivity-check.fields.status')}
          </Typography>
          <Chip
            size="small"
            color={status?.enabled ? 'success' : 'default'}
            label={t(
              status?.enabled
                ? 'settings.modals.connectivity-check.options.enabled'
                : 'settings.modals.connectivity-check.options.disabled',
            )}
          />
          <Chip
            size="small"
            color={status?.running ? 'info' : 'default'}
            label={t(
              status?.running
                ? 'settings.modals.connectivity-check.options.running'
                : 'settings.modals.connectivity-check.options.idle',
            )}
          />
          <Button
            size="small"
            variant="outlined"
            data-setting-target="settings.modals.connectivity-check.actions.runNow"
            disabled={status?.running}
            onClick={onRunNow}
            sx={{ marginLeft: 'auto' }}
          >
            {t('settings.modals.connectivity-check.actions.runNow')}
          </Button>
        </Stack>

        <Typography
          variant="body2"
          color="text.secondary"
          sx={{ wordBreak: 'break-all' }}
        >
          {t('settings.modals.connectivity-check.fields.nodePath')}:{' '}
          {status?.nodePath?.length ? status.nodePath.join(' → ') : '—'}
        </Typography>
        <Typography
          variant="body2"
          color="text.secondary"
          sx={{ wordBreak: 'break-all' }}
        >
          {t('settings.modals.connectivity-check.fields.currentSelection')}:{' '}
          {status?.currentSelection || '—'} ·{' '}
          {t('settings.modals.connectivity-check.fields.effectiveNode')}:{' '}
          {status?.currentNode || '—'}
        </Typography>
        <Typography
          variant="body2"
          color="text.secondary"
          sx={{ wordBreak: 'break-all' }}
        >
          {t('settings.modals.connectivity-check.fields.selectedNode')}:{' '}
          {status?.selectedNode || '—'}
        </Typography>
        <Typography variant="body2" color="text.secondary">
          {t('settings.modals.connectivity-check.fields.lastDelay')}:{' '}
          {status?.lastDelayMs == null ? '—' : `${status.lastDelayMs} ms`} ·{' '}
          {t('settings.modals.connectivity-check.fields.lastAction')}:{' '}
          {formatAction(status?.lastAction)}
        </Typography>
        <Typography variant="body2" color="text.secondary">
          {t('settings.modals.connectivity-check.fields.lastCheckedAt')}:{' '}
          {formatCheckedAt(status?.lastCheckedAt)}
        </Typography>
        {status?.message && (
          <Typography variant="body2" sx={{ mt: 0.5 }}>
            {status.message}
          </Typography>
        )}

        <Typography variant="subtitle2" sx={{ mt: 1.5, mb: 0.5 }}>
          {t('settings.modals.connectivity-check.fields.probed')}
        </Typography>
        <Typography variant="body2" color="text.secondary" sx={{ mb: 0.5 }}>
          {t('settings.modals.connectivity-check.fields.bestCandidate')}:{' '}
          {status?.bestCandidate || '—'}
          {status?.bestDelayMs == null ? '' : ` (${status.bestDelayMs} ms)`}
        </Typography>
        {probed.length === 0 ? (
          <Typography variant="body2" color="text.secondary">
            {t('settings.modals.connectivity-check.messages.noProbed')}
          </Typography>
        ) : (
          <List dense disablePadding>
            {probed.map((item) => (
              <ListItem
                key={`${item.stage}-${item.node}-${item.delayMs}-${item.ok}`}
                disableGutters
                sx={{ py: 0.25 }}
              >
                {item.ok ? (
                  <CheckRounded color="success" fontSize="small" />
                ) : (
                  <CloseRounded color="error" fontSize="small" />
                )}
                <ListItemText
                  sx={{ ml: 1 }}
                  primary={
                    <Stack
                      direction="row"
                      spacing={0.75}
                      sx={{ alignItems: 'center' }}
                    >
                      <Chip
                        size="small"
                        variant="outlined"
                        label={formatStage(item.stage)}
                        sx={{ height: 18, fontSize: '0.68rem' }}
                      />
                      <Typography
                        variant="body2"
                        sx={{ wordBreak: 'break-all' }}
                      >
                        {item.node}
                      </Typography>
                    </Stack>
                  }
                  secondary={
                    item.ok
                      ? `${item.delayMs} ms`
                      : t(
                          'settings.modals.connectivity-check.options.probeFailed',
                        )
                  }
                />
              </ListItem>
            ))}
          </List>
        )}

        <Typography variant="subtitle2" sx={{ mt: 1.5, mb: 0.5 }}>
          {t('settings.modals.connectivity-check.fields.logs')}
        </Typography>
        <Box
          sx={{
            maxHeight: 220,
            overflowY: 'auto',
            whiteSpace: 'pre-wrap',
            wordBreak: 'break-all',
            fontFamily: 'monospace',
            fontSize: '0.75rem',
            lineHeight: 1.5,
            p: 1,
            border: 1,
            borderColor: 'divider',
            borderRadius: 1,
            color: 'text.secondary',
          }}
        >
          {logs.length === 0
            ? t('settings.modals.connectivity-check.messages.noLogs')
            : logs.join('\n')}
        </Box>
      </Box>
    </BaseDialog>
  )
})
